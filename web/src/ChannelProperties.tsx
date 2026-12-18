// A channel's own properties (D23): free keys and values in its `_channel.md`, beside
// Sideband's. No field is predefined: the editor suggests the keys peer channels use, and for
// a key the values they use, and gives a value the type peers give it. Sideband gives no
// property any meaning; values from others are shown as text (C39), and only email addresses,
// phone numbers and http(s) addresses become links. In the editor, rows are dragged by their
// handle (or moved with the arrow keys on it) to change the order the channel shows them in.
import { useMemo, useRef, useState, type FormEvent, type KeyboardEvent, type PointerEvent } from 'react'
import { api, ApiError, type Channel, type PropertyInput, type PropertyValue } from './api'
import { t } from './i18n'

type Kind = 'text' | 'number' | 'boolean' | 'list'
interface Row {
  id: number
  /** The key as it is in the vault; null for a new row. */
  original: string | null
  key: string
  kind: Kind
  value: string
  /** A map or nested list, made in Obsidian: shown, kept or removed, never edited here. */
  fixed: boolean
}

/** Sideband's own properties, never a channel's (the server refuses them too). */
const OWN = ['type', 'name', 'topic', 'archived', 'created', 'created_by', 'updated', 'updated_by', 'renamed_from', 'renamed', 'geo']
const KEY = /^[\p{L}\p{N}_-](?:[\p{L}\p{N} _-]{0,62}[\p{L}\p{N}_-])?$/u

const isScalar = (v: PropertyValue): v is string => typeof v === 'string'
const isFixed = (v: PropertyValue) => !(isScalar(v) || (Array.isArray(v) && v.every(isScalar)))
/** Text that is a number as JSON would write it back: `48000`, `1.5`; not `00123`, `1e3`. */
const numeric = (s: string) => s.trim() !== '' && String(Number(s)) === s
const boolish = (s: string) => s === 'true' || s === 'false'

/** The type a key's values have, in this channel and its peers. */
function kindOf(values: PropertyValue[]): Kind {
  const vs = values.filter((v) => v !== null && v !== '')
  if (vs.length === 0) return 'text'
  if (vs.every(Array.isArray)) return 'list'
  if (vs.every((v) => isScalar(v) && boolish(v))) return 'boolean'
  if (vs.every((v) => isScalar(v) && numeric(v))) return 'number'
  return 'text'
}

function asText(v: PropertyValue, kind: Kind): string {
  if (Array.isArray(v)) return kind === 'list' ? v.map((x) => (isScalar(x) ? x : JSON.stringify(x))).join('\n') : v.join(', ')
  if (v === null) return ''
  if (typeof v === 'object') return JSON.stringify(v)
  return v
}

/** The value to send, or a problem with it. */
function input(r: Row): PropertyInput | { problem: string } {
  switch (r.kind) {
    case 'number': {
      const n = Number(r.value.trim())
      return r.value.trim() !== '' && Number.isFinite(n) ? n : { problem: t('{key}: not a number', { key: r.key }) }
    }
    case 'boolean':
      return r.value === 'true'
    case 'list':
      return r.value
        .split('\n')
        .map((x) => x.trim())
        .filter((x) => x !== '')
    default:
      return /[\n\r]/.test(r.value) ? { problem: t('{key}: one line', { key: r.key }) } : r.value
  }
}

/** What VaultDB gives back for a value once written: to tell whether a row changed. */
const written = (v: PropertyInput): PropertyValue => (Array.isArray(v) ? v.map((x) => String(x)) : String(v))
const same = (a: PropertyValue, b: PropertyValue) => JSON.stringify(a) === JSON.stringify(b)

/** Peers' keys and values: what the editor suggests. Peers are all channels for now (D23). */
function usage(peers: Channel[]) {
  const byKey = new Map<string, PropertyValue[]>()
  for (const c of peers)
    for (const [k, v] of Object.entries(c.properties ?? {})) {
      if (!byKey.has(k)) byKey.set(k, [])
      byKey.get(k)!.push(v)
    }
  return byKey
}

// ——— Showing ———

function ValueText({ text }: { text: string }) {
  const s = text.trim()
  if (/^https?:\/\/\S+$/i.test(s)) {
    try {
      const u = new URL(s)
      if (u.protocol === 'http:' || u.protocol === 'https:')
        return (
          <a href={u.href} target="_blank" rel="noopener noreferrer nofollow">
            {s}
          </a>
        )
    } catch {
      // Not a URL after all: text.
    }
  }
  if (/^[^\s@<>]+@[^\s@<>]+\.[^\s@<>]+$/.test(s)) return <a href={`mailto:${encodeURIComponent(s).replace('%40', '@')}`}>{s}</a>
  if (/^\+?[\d\s().-]+$/.test(s) && s.replace(/\D/g, '').length >= 6)
    return <a href={`tel:${s.replace(/[^\d+]/g, '')}`}>{s}</a>
  return <>{text}</>
}

function Value({ k, v, onFind }: { k: string; v: PropertyValue; onFind: (k: string, v: string) => void }) {
  if (Array.isArray(v) && v.every(isScalar))
    return (
      <ul className="prop-list">
        {v.map((x, i) => (
          <li key={i}>
            <Value k={k} v={x} onFind={onFind} />
          </li>
        ))}
      </ul>
    )
  if (!isScalar(v)) return <code className="prop-fixed">{asText(v, 'text')}</code>
  return (
    <span className="prop-value">
      <ValueText text={v} />
      {v.trim() !== '' && (
        <button
          className="quiet find"
          title={t('Channels where {key} is {value}', { key: k, value: v })}
          aria-label={t('Channels where {key} is {value}', { key: k, value: v })}
          onClick={() => onFind(k, v)}
        >
          ⌕
        </button>
      )}
    </span>
  )
}

/** The channel's properties, in the order written. */
export function Properties({ channel, onFind }: { channel: Channel; onFind: (k: string, v: string) => void }) {
  const entries = Object.entries(channel.properties ?? {})
  if (entries.length === 0) return null
  return (
    <dl className="facts properties">
      {entries.map(([k, v]) => (
        <div key={k} className="prop">
          <dt>{k}</dt>
          <dd>
            <Value k={k} v={v} onFind={onFind} />
          </dd>
        </div>
      ))}
    </dl>
  )
}

// ——— Editing ———

let nextId = 1
function rowsOf(c: Channel, kinds: Map<string, PropertyValue[]>): Row[] {
  return Object.entries(c.properties ?? {}).map(([k, v]) => {
    const kind = Array.isArray(v) && v.every(isScalar) ? 'list' : kindOf(kinds.get(k) ?? [v])
    return { id: nextId++, original: k, key: k, kind, value: asText(v, kind), fixed: isFixed(v) }
  })
}

export function PropertiesEditor({
  channel,
  peers,
  onDone,
}: {
  channel: Channel
  peers: Channel[]
  onDone: (c: Channel | null) => void
}) {
  const used = useMemo(() => usage(peers), [peers])
  // My changes are from `origin`, the properties as I started; they are saved over `revision`.
  const [origin, setOrigin] = useState(channel)
  const [revision, setRevision] = useState(channel.revision)
  const [rows, setRows] = useState<Row[]>(() => rowsOf(channel, used))
  const [conflict, setConflict] = useState<Channel | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)

  const change = (id: number, f: Partial<Row>) => setRows((rs) => rs.map((r) => (r.id === id ? { ...r, ...f } : r)))
  // Moving rows: by the handle, with a pointer (mouse, pen or touch) or the arrow keys.
  const rowEls = useRef(new Map<number, HTMLElement>())
  const [dragging, setDragging] = useState<number | null>(null)
  const move = (id: number, to: number) =>
    setRows((rs) => {
      const from = rs.findIndex((r) => r.id === id)
      if (from < 0 || to < 0 || to >= rs.length || to === from) return rs
      const next = [...rs]
      next.splice(to, 0, ...next.splice(from, 1))
      return next
    })
  const onHandleDown = (id: number) => (e: PointerEvent<HTMLButtonElement>) => {
    if (e.button !== 0) return
    e.currentTarget.setPointerCapture(e.pointerId)
    setDragging(id)
  }
  const onHandleMove = (id: number) => (e: PointerEvent<HTMLButtonElement>) => {
    if (dragging !== id) return
    // Its place: after every other row whose middle is above the pointer.
    const to = rows.filter((r) => {
      const b = r.id !== id && rowEls.current.get(r.id)?.getBoundingClientRect()
      return b && e.clientY > b.top + b.height / 2
    }).length
    move(id, to)
  }
  const onHandleKey = (id: number) => (e: KeyboardEvent<HTMLButtonElement>) => {
    const i = rows.findIndex((r) => r.id === id)
    const to = e.key === 'ArrowUp' ? i - 1 : e.key === 'ArrowDown' ? i + 1 : e.key === 'Home' ? 0 : e.key === 'End' ? rows.length - 1 : null
    if (to === null) return
    e.preventDefault()
    move(id, to)
  }
  const add = (key = '') =>
    setRows((rs) => [...rs, { id: nextId++, original: null, key, kind: kindOf(used.get(key) ?? []), value: '', fixed: false }])

  const keys = rows.map((r) => r.key.trim())
  const suggestedKeys = [...used.keys()].filter((k) => !keys.includes(k)).sort((a, b) => a.localeCompare(b))
  const keyProblem = (r: Row): string | null => {
    const k = r.key.trim()
    if (k === '') return t('A property needs a name.')
    if (OWN.some((o) => o.toLowerCase() === k.toLowerCase())) return t('{key} is Sideband’s own: choose another name.', { key: k })
    if (keys.filter((x) => x === k).length > 1) return t('{key} is there twice.', { key: k })
    if (r.original !== k && !KEY.test(k)) return t('A name is 1 to 64 letters, digits, spaces, “_” or “-”.')
    return null
  }

  /** My change: from `origin` to these rows, or the first problem. */
  const diff = (from: Channel) => {
    const set: Record<string, PropertyInput> = {}
    const remove: string[] = []
    const kept = new Set<string>()
    for (const r of rows) {
      const k = r.key.trim()
      const p = keyProblem(r)
      if (p) return { problem: p }
      if (r.original !== null && r.original !== k) remove.push(r.original)
      kept.add(k)
      if (r.fixed) continue
      const v = input(r)
      if (typeof v === 'object' && !Array.isArray(v)) return { problem: v.problem }
      const now = from.properties?.[k]
      if (now === undefined || !same(now, written(v)) || r.original !== k) set[k] = v
    }
    for (const k of Object.keys(from.properties ?? {})) if (!kept.has(k) && !remove.includes(k)) remove.push(k)
    const removed = remove.filter((k) => !(k in set))
    // The order the vault would keep: the keys there, less those removed, then new ones. If the
    // rows want another, the order goes too, with every value (the keys that move are written again).
    const there = Object.keys(from.properties ?? {})
    const natural = [...there.filter((k) => !removed.includes(k)), ...keys.filter((k) => !there.includes(k))]
    if (natural.join('\n') === keys.join('\n')) return { set, remove: removed }
    for (const r of rows) {
      if (r.fixed) continue
      set[r.key.trim()] = input(r) as PropertyInput
    }
    return { set, remove: removed, order: keys }
  }

  const save = async (e?: FormEvent) => {
    e?.preventDefault()
    setError(null)
    const d = diff(origin)
    if ('problem' in d) {
      setError(d.problem ?? null)
      return
    }
    if (Object.keys(d.set).length === 0 && d.remove.length === 0) {
      onDone(null)
      return
    }
    setBusy(true)
    try {
      onDone(await api.changeChannel(channel.name, revision, { properties: d }))
    } catch (err) {
      const x = err as ApiError
      if (x.kind === 'channel_changed' && x.extra.current) setConflict(x.extra.current as Channel)
      else setError(x.message)
    } finally {
      setBusy(false)
    }
  }

  return (
    <form className="channel-form properties-editor" onSubmit={save}>
      <h3>{t('Properties')}</h3>
      <p className="hint">
        {t('Facts about what the channel stands for, as names and values. Other channels’ names are suggested as you type. Sideband only shows them and finds channels by them.')}
      </p>
      {conflict && (
        <div className="conflict" role="alert">
          <p>
            {conflict.updated_by
              ? t('This channel was changed by {who} since you started editing.', { who: conflict.updated_by })
              : t('This channel was changed elsewhere since you started editing.')}
          </p>
          <Properties channel={conflict} onFind={() => {}} />
          <p>
            <button
              type="button"
              className="quiet"
              onClick={() => {
                setRevision(conflict.revision)
                setConflict(null)
              }}
            >
              {t('Apply my changes to it')}
            </button>
            <button
              type="button"
              className="quiet"
              onClick={() => {
                setOrigin(conflict)
                setRevision(conflict.revision)
                setRows(rowsOf(conflict, used))
                setConflict(null)
              }}
            >
              {t('Start again from it')}
            </button>
          </p>
        </div>
      )}
      <datalist id="prop-keys">
        {suggestedKeys.map((k) => (
          <option key={k} value={k} />
        ))}
      </datalist>
      {rows.length === 0 && <p className="hint">{t('No properties yet.')}</p>}
      {rows.map((r) => {
        const values = [...new Set((used.get(r.key.trim()) ?? []).flatMap((v) => (Array.isArray(v) ? v : [v])).filter(isScalar))]
          .filter((v) => v !== '')
          .slice(0, 50)
        const list = `prop-values-${r.id}`
        const problem = r.key.trim() !== '' ? keyProblem(r) : null
        return (
          <fieldset
            key={r.id}
            className={`prop-row${dragging === r.id ? ' dragging' : ''}`}
            ref={(el) => {
              if (el) rowEls.current.set(r.id, el)
              else rowEls.current.delete(r.id)
            }}
          >
            <button
              type="button"
              className="quiet handle"
              onPointerDown={onHandleDown(r.id)}
              onPointerMove={onHandleMove(r.id)}
              onPointerUp={() => setDragging(null)}
              onPointerCancel={() => setDragging(null)}
              onKeyDown={onHandleKey(r.id)}
              aria-label={t('Move {key}: drag, or use the arrow keys', { key: r.key || t('this property') })}
              title={t('Drag to change the order')}
            >
              ⠿
            </button>
            <input
              className="prop-key"
              value={r.key}
              onChange={(e) => {
                const key = e.target.value
                // A new property takes the type its name has elsewhere.
                change(r.id, r.original === null && used.has(key.trim()) ? { key, kind: kindOf(used.get(key.trim())!) } : { key })
              }}
              list="prop-keys"
              placeholder={t('name')}
              aria-label={t('Name')}
              aria-invalid={problem ? true : undefined}
              disabled={r.fixed}
            />
            <select
              className="prop-kind"
              value={r.kind}
              onChange={(e) => change(r.id, { kind: e.target.value as Kind, value: e.target.value === 'boolean' ? 'true' : r.value })}
              aria-label={t('Type')}
              disabled={r.fixed}
            >
              <option value="text">{t('Text')}</option>
              <option value="number">{t('Number')}</option>
              <option value="boolean">{t('Yes or no')}</option>
              <option value="list">{t('List')}</option>
            </select>
            {r.fixed ? (
              <code className="prop-fixed">{r.value}</code>
            ) : r.kind === 'boolean' ? (
              <select className="prop-input" value={r.value === 'false' ? 'false' : 'true'} onChange={(e) => change(r.id, { value: e.target.value })} aria-label={t('Value')}>
                <option value="true">{t('yes')}</option>
                <option value="false">{t('no')}</option>
              </select>
            ) : r.kind === 'list' ? (
              <textarea
                className="prop-input"
                value={r.value}
                onChange={(e) => change(r.id, { value: e.target.value })}
                rows={Math.max(2, r.value.split('\n').length)}
                placeholder={t('one item per line')}
                aria-label={t('Value')}
              />
            ) : (
              <input
                className="prop-input"
                value={r.value}
                onChange={(e) => change(r.id, { value: e.target.value })}
                list={values.length ? list : undefined}
                inputMode={r.kind === 'number' ? 'decimal' : undefined}
                aria-label={t('Value')}
              />
            )}
            {values.length > 0 && (
              <datalist id={list}>
                {values.map((v) => (
                  <option key={v} value={v} />
                ))}
              </datalist>
            )}
            <button
              type="button"
              className="quiet remove"
              onClick={() => setRows((rs) => rs.filter((x) => x.id !== r.id))}
              aria-label={t('Remove {key}', { key: r.key || t('this property') })}
              title={t('Remove {key}', { key: r.key || t('this property') })}
            >
              ×
            </button>
            {problem && <p className="error prop-problem">{problem}</p>}
          </fieldset>
        )
      })}
      <div className="prop-add">
        <button type="button" className="quiet" onClick={() => add()}>
          {t('Add a property')}
        </button>
        {suggestedKeys.slice(0, 8).map((k) => (
          <button type="button" key={k} className="quiet chip" onClick={() => add(k)} title={t('Used in other channels')}>
            + {k}
          </button>
        ))}
      </div>
      {error && <p role="alert" className="error">{error}</p>}
      <div className="entry-actions">
        <button type="submit" disabled={busy || conflict !== null}>
          {t('Save')}
        </button>
        <button type="button" className="quiet" onClick={() => onDone(null)}>
          {t('Cancel')}
        </button>
      </div>
    </form>
  )
}
