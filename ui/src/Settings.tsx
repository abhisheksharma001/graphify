// Orgs, keys and retention.
//
// This is the only screen that sends a key anywhere, and the rules it works under are the
// reason it looks the way it does. A key goes up and a *status* comes back — a name, a
// flag and four characters — so there is no response on this page that could carry a key
// even if something asked for one. The field a key is typed into is uncontrolled and is
// cleared before the request leaves, so the value lives in one local variable for the
// length of one `await` and is in neither React state nor the DOM afterwards.
//
// The browser never talks to a provider. "Test connection" asks the engine to make one `GET`
// with the key it already holds, and reads the verdict.

import { Fragment, useEffect, useId, useRef, useState } from 'react'
import * as api from './api'
import { Unauthorized } from './api'
import type { Org, SecretStatus, Source } from './api'

/** The engine's cap on an uploaded file, in bytes (S-131). Stated here too so a file that
 * is too big is refused before it is read into the page, in the engine's own terms. The
 * engine checks again: this is a courtesy, not the limit. */
const MAX_UPLOAD_BYTES = 8 * 1024 * 1024

/** The engine's cap on retention, D-5. Stated here too so the field can refuse a number
 * before it is sent, rather than only reporting the engine's refusal afterwards. */
const MAX_KEEP_DAYS = 14

/** Provider names as people write them, not as the API spells them. */
const LABELS: Record<string, string> = {
  vapi: 'Vapi',
  bland: 'Bland',
  elevenlabs: 'ElevenLabs Agents',
  file: 'File import',
  livekit: 'LiveKit Cloud',
  twilio: 'Twilio Voice',
  anthropic: 'Anthropic',
  openai: 'OpenAI',
  typesafe: 'TypeSafe',
}

export const label = (name: string) => LABELS[name] ?? name

/** What a key is called beside the field it is typed into, where "<provider> key" would
 * not say which one. A provider that takes a pair names each half. */
const KEY_LABELS: Record<string, string> = {
  twilio_account_sid: 'Twilio account SID',
  twilio: 'Twilio auth token',
  livekit: 'LiveKit session token',
  livekit_project: 'LiveKit project ID',
}

/** Said wherever a source nobody has read a real account with is offered or in use. */
const UNPROVEN =
  'Unproven: this connector has never been run against the live service. Check what it shows against the provider’s own dashboard before relying on it.'

export const keyLabel = (name: string) => KEY_LABELS[name] ?? `${label(name)} key`

/** What a connection test that passed says. A source with agents says how many it found.
 * One the engine says has none — a carrier account has calls and no agents — is not said
 * to have "returned 0 assistants", which reads as something missing. When the engine has
 * not said which kind this is, the count is shown as it always was. */
const passed = (provider: string, source: Source | null, assistants: number) =>
  source?.catalog === false
    ? `${label(provider)} accepted the credentials.`
    : `${label(provider)} returned ${assistants} assistants.`

const message = (e: unknown) => (e instanceof Error ? e.message : String(e))

/** What a stored key is allowed to look like: the word, and the tail if there is one. A
 * value too short for a tail is still set, and says so. */
function Stored({ status }: { status: SecretStatus }) {
  if (!status.set) return <span className="hint">not set</span>
  return (
    <span className="stored">
      set{status.last4 && <> · ••••{status.last4}</>}
    </span>
  )
}

/** One key: what is stored, and a field to replace it.
 *
 * `save` returns the whole new status list, because that is what the engine answers with
 * — the caller writes it back rather than assuming what landed. */
function KeyField({
  status,
  hint,
  save,
  onError,
}: {
  status: SecretStatus
  hint: string
  save: (value: string) => Promise<SecretStatus[]>
  onError: (e: unknown) => void
}) {
  const field = useRef<HTMLInputElement>(null)
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)
  // Made here, not out of the key's name: two orgs on one source each have a field for the
  // same key, and two fields with one id is a label that focuses the other org's box.
  const id = useId()

  async function submit(e: React.FormEvent) {
    e.preventDefault()
    const el = field.current
    const value = el?.value.trim()
    if (!el || !value) return
    // Cleared before the request goes out, not after it comes back. A key sitting in an
    // input while the network is slow is a key on screen, and a failed save must not
    // leave one there either — retyping it is the cheaper half of that trade.
    el.value = ''
    setBusy(true)
    setFailed(null)
    try {
      await save(value)
    } catch (err) {
      if (err instanceof Unauthorized) onError(err)
      else setFailed(message(err))
    } finally {
      setBusy(false)
    }
  }

  return (
    <form className="key" onSubmit={submit}>
      <label htmlFor={id}>{keyLabel(status.name)}</label>
      <Stored status={status} />
      <input
        id={id}
        type="password"
        ref={field}
        autoComplete="off"
        placeholder={status.set ? 'Replace it' : 'Paste it'}
        aria-describedby={`${id}-hint`}
      />
      <button type="submit" disabled={busy}>
        {busy ? 'Saving…' : 'Save'}
      </button>
      <p className="hint span" id={`${id}-hint`}>
        {hint}
      </p>
      {failed && (
        <p className="error span" role="alert">
          {failed}
        </p>
      )}
    </form>
  )
}

/** Retention, per org. Both fields go up together: they are both nullable, so a request
 * that carried only one could not tell "leave it" from "clear it". */
function Limits({
  org,
  onSaved,
  onError,
}: {
  org: Org
  onSaved: () => void
  onError: (e: unknown) => void
}) {
  const [days, setDays] = useState(String(org.keep_days ?? MAX_KEEP_DAYS))
  const [max, setMax] = useState(org.max_calls === null ? '' : String(org.max_calls))
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)
  const [saved, setSaved] = useState(false)

  async function submit(e: React.FormEvent) {
    e.preventDefault()
    setBusy(true)
    setFailed(null)
    setSaved(false)
    try {
      // An empty box is "no limit", which is a setting and not a blank. Days always has
      // a number, because there is no such thing as keeping calls forever.
      await api.saveLimits(org.id, Number(days), max.trim() === '' ? null : Number(max))
      onSaved()
      setSaved(true)
    } catch (err) {
      if (err instanceof Unauthorized) onError(err)
      else setFailed(message(err))
    } finally {
      setBusy(false)
    }
  }

  return (
    <form className="limits" onSubmit={submit}>
      <label htmlFor={`days-${org.id}`}>Keep for</label>
      <span className="unit">
        <input
          id={`days-${org.id}`}
          type="number"
          min={1}
          max={MAX_KEEP_DAYS}
          required
          value={days}
          onChange={(e) => setDays(e.target.value)}
        />
        days
      </span>
      <label htmlFor={`max-${org.id}`}>At most</label>
      <span className="unit">
        <input
          id={`max-${org.id}`}
          type="number"
          min={1}
          placeholder="no limit"
          value={max}
          onChange={(e) => setMax(e.target.value)}
        />
        calls
      </span>
      <button type="submit" disabled={busy}>
        {busy ? 'Saving…' : 'Save'}
      </button>
      <p className="hint span">
        {MAX_KEEP_DAYS} days is the cap and cannot be raised here. Whatever falls outside
        either limit is deleted on the next sync.
      </p>
      {saved && (
        <p className="hint span" role="status">
          Saved.
        </p>
      )}
      {failed && (
        <p className="error span" role="alert">
          {failed}
        </p>
      )}
    </form>
  )
}

/** Ask the engine to spend one `GET` on the org's key and say what came back. */
function TestKey({
  org,
  provider,
  source,
  onError,
}: {
  org: number
  provider: string
  source: Source | null
  onError: (e: unknown) => void
}) {
  const [busy, setBusy] = useState(false)
  const [result, setResult] = useState<string | null>(null)
  const [ok, setOk] = useState(false)

  async function run() {
    setBusy(true)
    setResult(null)
    try {
      const answer = await api.testOrg(org)
      setOk(answer.ok)
      // A key that does not work is an answer, so it is reported in the same place and
      // in the same words as one that does — with the verdict written out, never left to
      // a colour to carry.
      setResult(answer.ok ? passed(provider, source, answer.assistants) : answer.error)
    } catch (err) {
      if (err instanceof Unauthorized) onError(err)
      else {
        setOk(false)
        setResult(message(err))
      }
    } finally {
      setBusy(false)
    }
  }

  return (
    <p className="test">
      <button type="button" onClick={run} disabled={busy}>
        {busy ? 'Testing…' : 'Test connection'}
      </button>
      {result && (
        <span className={ok ? 'verdict ok' : 'verdict bad'} role="status">
          <b>{ok ? 'Works' : 'Failed'}</b> {result}
        </span>
      )}
    </p>
  )
}

type Format = 'json' | 'csv'

/** Said when a CSV is sent without its map. Named, because this one refusal is about the
 * map and every other is about the file, and the form marks the field the sentence is
 * about rather than whichever one comes first. */
const NEEDS_MAP = 'A CSV needs a map: a JSON file saying which column is which record key.'

/** A file of calls, for an org that is filled by import (S-131).
 *
 * The page reads the chosen file as text and sends it; it does not parse it, check it or
 * decide anything about it. Whether the file is good, what landed and what retention
 * removed are the engine's to say, and what it says is shown as it said it — the same
 * report `graphify import` prints. A refusal is shown the same way, whole: the record and
 * the reason. One bad record and nothing is written, so "Check" and "Import" differ only
 * in whether a good file is stored. */
function ImportFile({
  org,
  onImported,
  onError,
}: {
  org: Org
  onImported: () => void
  onError: (e: unknown) => void
}) {
  const [format, setFormat] = useState<Format>('json')
  const [file, setFile] = useState<File | null>(null)
  const [map, setMap] = useState<File | null>(null)
  const [busy, setBusy] = useState<'check' | 'import' | null>(null)
  const [report, setReport] = useState<string | null>(null)
  const [failed, setFailed] = useState<string | null>(null)

  function choose(picked: File | null) {
    setFile(picked)
    setReport(null)
    setFailed(null)
    // A guess from the name, shown in the box beside it and changeable there.
    if (picked) setFormat(/\.csv$/i.test(picked.name) ? 'csv' : 'json')
  }

  async function run(dryRun: boolean) {
    if (!file) return
    setReport(null)
    setFailed(null)
    if (file.size > MAX_UPLOAD_BYTES) {
      setFailed(
        `${file.name} is ${(file.size / (1024 * 1024)).toFixed(1)} MiB. An upload is at most ${MAX_UPLOAD_BYTES / (1024 * 1024)} MiB; import a bigger file with \`graphify import\`.`,
      )
      return
    }
    if (format === 'csv' && !map) {
      setFailed(NEEDS_MAP)
      return
    }
    setBusy(dryRun ? 'check' : 'import')
    try {
      const upload =
        format === 'csv' && map
          ? { format, file: await file.text(), map: await map.text(), dry_run: dryRun }
          : { format, file: await file.text(), dry_run: dryRun }
      const answer = await api.importFile(org.id, upload)
      setReport(answer.report)
      if (!answer.dry_run) onImported()
    } catch (err) {
      if (err instanceof Unauthorized) onError(err)
      else setFailed(message(err))
    } finally {
      setBusy(null)
    }
  }

  return (
    <form
      className="import"
      onSubmit={(e) => {
        e.preventDefault()
        void run(false)
      }}
    >
      <label htmlFor={`import-file-${org.id}`}>Import a file</label>
      {/* The limit and the refusal are both about this file, so the field carries them:
          a reader who lands on it hears how big a file may be before choosing one, and
          hears why the last one was turned down when they come back to choose another. */}
      <input
        id={`import-file-${org.id}`}
        type="file"
        accept=".json,.jsonl,.ndjson,.csv,application/json,text/csv"
        onChange={(e) => choose(e.target.files?.[0] ?? null)}
        aria-invalid={failed !== null && failed !== NEEDS_MAP}
        aria-describedby={
          failed === null
            ? `import-hint-${org.id}`
            : `import-hint-${org.id} import-error-${org.id}`
        }
      />
      <label htmlFor={`import-format-${org.id}`}>Read it as</label>
      <select
        id={`import-format-${org.id}`}
        value={format}
        onChange={(e) => setFormat(e.target.value as Format)}
      >
        <option value="json">Call records (JSON or JSON Lines)</option>
        <option value="csv">CSV, with a map</option>
      </select>
      {format === 'csv' && (
        <>
          <label htmlFor={`import-map-${org.id}`}>Its map</label>
          <input
            id={`import-map-${org.id}`}
            type="file"
            accept=".json,application/json"
            aria-required="true"
            aria-invalid={failed === NEEDS_MAP}
            aria-describedby={failed === null ? undefined : `import-error-${org.id}`}
            onChange={(e) => {
              setMap(e.target.files?.[0] ?? null)
              setReport(null)
              setFailed(null)
            }}
          />
        </>
      )}
      <p className="span row">
        <button type="button" disabled={!file || busy !== null} onClick={() => void run(true)}>
          {busy === 'check' ? 'Checking…' : 'Check'}
        </button>
        <button type="submit" disabled={!file || busy !== null}>
          {busy === 'import' ? 'Importing…' : 'Import'}
        </button>
      </p>
      <p className="hint span" id={`import-hint-${org.id}`}>
        Up to {MAX_UPLOAD_BYTES / (1024 * 1024)} MiB, read by the engine on this machine and
        stored nowhere but its database. One bad record and nothing is written. Retention
        applies as soon as the file lands, so calls older than this org keeps are removed
        and counted. Check reads the whole file and writes nothing.
      </p>
      {report && (
        <pre className="report span" role="status">
          {report}
        </pre>
      )}
      {failed && (
        <p className="error span" role="alert" id={`import-error-${org.id}`}>
          <b>Nothing was imported.</b> {failed}
        </p>
      )}
    </form>
  )
}

/** One org: its key and its connectivity, or its import; and its retention. */
function OrgCard({
  org,
  source,
  onSaved,
  onError,
}: {
  org: Org
  /** What the engine said about this org's source, or null when it has not. */
  source: Source | null
  onSaved: () => void
  onError: (e: unknown) => void
}) {
  const [keys, setKeys] = useState<SecretStatus[] | null>(null)

  useEffect(() => {
    let live = true
    api
      .secrets(org.id)
      .then((list) => live && setKeys(list))
      .catch((e: unknown) => live && onError(e))
    return () => {
      live = false
    }
  }, [org.id, onError])

  // The engine lists the keys this org's provider takes, so an org filled from a file
  // comes back with none: no field to type into and no connection to test.
  const provider = org.provider ?? 'unknown'

  return (
    <section className="card org">
      <h3>{org.name}</h3>
      <p className="sub">Source: {label(provider)}</p>
      {source?.proven === false && <p className="hint">{UNPROVEN}</p>}
      {keys === null ? (
        <p className="notice">Loading…</p>
      ) : keys.length === 0 ? (
        <p className="hint">
          This source has no key. Its calls arrive by import, and nothing is fetched for it.
        </p>
      ) : (
        keys.map((status) => (
          <KeyField
            key={status.name}
            status={status}
            hint={`Stored encrypted. It is sent to ${label(provider)} by the engine and is never returned to this page.`}
            save={(value) =>
              api.setSecret(org.id, status.name, value).then((list) => {
                setKeys(list)
                return list
              })
            }
            onError={onError}
          />
        ))
      )}
      {keys !== null && keys.length > 0 && (
        <TestKey org={org.id} provider={provider} source={source} onError={onError} />
      )}
      {/* A source with no key is one filled by import: this is where its calls come in. */}
      {keys !== null && keys.length === 0 && (
        <ImportFile org={org} onImported={onSaved} onError={onError} />
      )}
      <Limits org={org} onSaved={onSaved} onError={onError} />
    </section>
  )
}

/** The "+" flow, in one submit: make the org on a provider, store that provider's keys,
 * then test them. Separate requests because they are separate things, and the order is
 * what makes the last one meaningful. A provider with no key stops after the first. */
function AddOrg({
  sources,
  onAdded,
  onError,
}: {
  sources: Source[]
  onAdded: () => void
  onError: (e: unknown) => void
}) {
  const [open, setOpen] = useState(false)
  const [name, setName] = useState('')
  const [provider, setProvider] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)
  const [note, setNote] = useState<string | null>(null)
  // One uncontrolled field per key the chosen provider takes, for the reason `KeyField`
  // gives: a key is never React state.
  const fields = useRef(new Map<string, HTMLInputElement>())
  // Closing the form — Cancel, or an org added — puts focus back on the button that opened
  // it. Both of those buttons go with the form, and focus left on nothing starts again
  // from the top of the page, a whole screen of key fields above where the reader was.
  const opener = useRef<HTMLButtonElement>(null)
  const closed = useRef(false)
  useEffect(() => {
    if (open || !closed.current) return
    closed.current = false
    opener.current?.focus()
  }, [open])
  const close = () => {
    closed.current = true
    setOpen(false)
  }

  // The engine's first provider until the person picks another.
  const chosen = sources.find((s) => s.provider === provider) ?? sources[0]

  async function submit(e: React.FormEvent) {
    e.preventDefault()
    if (!chosen) return
    const keys = chosen.secrets
      .map((secret) => {
        const el = fields.current.get(secret)
        const value = el?.value.trim() ?? ''
        if (el) el.value = ''
        return { secret, value }
      })
      .filter((k) => k.value)
    setBusy(true)
    setFailed(null)
    setNote(null)
    try {
      const org = await api.createOrg(name.trim(), chosen.provider)
      for (const k of keys) await api.setSecret(org.id, k.secret, k.value)
      if (keys.length > 0 && keys.length < chosen.secrets.length) {
        // A provider that takes a pair cannot be asked anything with half of one. The
        // engine would say so as an error, about an org that was in fact created.
        setNote(
          `Stored ${keys.length} of the ${chosen.secrets.length} keys this source takes. The connection was not tested: add the rest below.`,
        )
      } else if (keys.length > 0) {
        const answer = await api.testOrg(org.id)
        // The org exists either way — a key that does not work is worth saying out loud,
        // but it is not a reason to have refused to create the org.
        setNote(
          !answer.ok
            ? `Key failed: ${answer.error}`
            : chosen.catalog === false
              ? 'Connection works.'
              : `Key works: ${answer.assistants} assistants.`,
        )
      }
      setName('')
      close()
      onAdded()
    } catch (err) {
      if (err instanceof Unauthorized) onError(err)
      else setFailed(message(err))
    } finally {
      setBusy(false)
    }
  }

  if (!open)
    return (
      <p className="add">
        <button type="button" ref={opener} onClick={() => setOpen(true)}>
          + Add an org
        </button>
        {note && (
          <span className="hint" role="status">
            {' '}
            {note}
          </span>
        )}
      </p>
    )

  return (
    <form className="card add-org" onSubmit={submit}>
      <h3>New org</h3>
      <label htmlFor="new-name">Name</label>
      <input
        id="new-name"
        autoFocus
        required
        value={name}
        onChange={(e) => setName(e.target.value)}
      />
      <label htmlFor="new-provider">Source</label>
      <select
        id="new-provider"
        value={chosen?.provider ?? ''}
        onChange={(e) => setProvider(e.target.value)}
        aria-describedby={chosen?.proven === false ? 'new-provider-unproven' : undefined}
      >
        {sources.map((s) => (
          <option key={s.provider} value={s.provider}>
            {label(s.provider)}
          </option>
        ))}
      </select>
      {chosen?.proven === false && (
        <p className="hint span" role="status" id="new-provider-unproven">
          {UNPROVEN}
        </p>
      )}
      {chosen?.secrets.map((secret) => (
        <Fragment key={`${chosen.provider}-${secret}`}>
          <label htmlFor={`new-key-${secret}`}>{keyLabel(secret)}</label>
          <input
            id={`new-key-${secret}`}
            type="password"
            ref={(el) => {
              if (el) fields.current.set(secret, el)
              else fields.current.delete(secret)
            }}
            autoComplete="off"
            placeholder="Optional"
          />
        </Fragment>
      ))}
      <p className="hint span">
        {chosen && chosen.secrets.length === 0
          ? 'This source has no key. The org is created empty and is filled by importing a file of calls.'
          : 'With a key, the org is created, the key is stored, and the connection is tested — in that order. Without one, the org is created and the key can be added below.'}{' '}
        The source cannot be changed afterwards.
      </p>
      <p className="span row">
        <button type="submit" disabled={busy || !chosen}>
          {busy ? 'Adding…' : 'Add'}
        </button>
        <button type="button" onClick={close}>
          Cancel
        </button>
      </p>
      {failed && (
        <p className="error span" role="alert">
          {failed}
        </p>
      )}
    </form>
  )
}

/** The install's own keys. One account pays for them and every org's work spends them, so
 * they are stored once, under no org. Two of them are model providers and one is not, which
 * is why this section is not called "model keys" any more. */
function InstallKeys({ onError }: { onError: (e: unknown) => void }) {
  const [keys, setKeys] = useState<SecretStatus[] | null>(null)

  useEffect(() => {
    let live = true
    api
      .globalSecrets()
      .then((list) => live && setKeys(list))
      .catch((e: unknown) => live && onError(e))
    return () => {
      live = false
    }
  }, [onError])

  return (
    <section className="card org">
      <h3>Install keys</h3>
      <p className="sub">
        Held once for the whole install, not by any org. Nothing here is called on its own:
        every run shows its cost and waits to be told to go.
      </p>
      {keys === null ? (
        <p className="notice">Loading…</p>
      ) : (
        keys.map((status) => (
          <KeyField
            key={status.name}
            status={status}
            hint="Stored encrypted, once, for the whole install."
            save={(value) =>
              api.setGlobalSecret(status.name, value).then((list) => {
                setKeys(list)
                return list
              })
            }
            onError={onError}
          />
        ))
      )}
    </section>
  )
}

export default function Settings({
  orgs,
  onOrgs,
  onError,
}: {
  orgs: Org[]
  onOrgs: () => void
  onError: (e: unknown) => void
}) {
  const [sources, setSources] = useState<Source[]>([])

  useEffect(() => {
    let live = true
    api
      .sources()
      .then((list) => live && setSources(list))
      .catch((e: unknown) => live && onError(e))
    return () => {
      live = false
    }
  }, [onError])

  return (
    <div className="settings">
      <section className="card">
        <h2>Settings</h2>
        <p className="sub">
          Keys are stored encrypted and are never sent back to this page — a saved key
          shows as its last four characters and nothing more.
        </p>
      </section>

      {orgs.map((org) => (
        // Keyed by id, so the fields of one org are never the fields of another with the
        // values swapped underneath them.
        <OrgCard key={org.id} org={org} source={api.sourceOf(org, sources)} onSaved={onOrgs} onError={onError} />
      ))}

      <AddOrg sources={sources} onAdded={onOrgs} onError={onError} />
      <InstallKeys onError={onError} />
    </div>
  )
}
