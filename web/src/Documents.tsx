// A channel's documents (D22): every attachment is a document's first version, and posts
// publish new versions. Listed newest first, or by relevance to a text search; filtered by
// author, tag and dates, the dates chosen on a calendar shaded by how many versions were
// published each day.
import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { api, ApiError, type Doc, type DocList, type Kind } from './api'
import { locale, plural, t } from './i18n'
import { full, when } from './time'

/** A local day, `YYYY-MM-DD`. */
type Day = string
const pad = (n: number) => String(n).padStart(2, '0')
const dayOf = (d: Date): Day => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`
const dateOf = (day: Day) => {
  const [y, m, d] = day.split('-').map(Number)
  return new Date(y, m - 1, d)
}
const nextDay = (day: Day) => {
  const d = dateOf(day)
  d.setDate(d.getDate() + 1)
  return dayOf(d)
}

interface Range {
  from: Day
  to: Day
}

/** `[bracketed]` words of a search snippet, marked. */
export function Snippet({ text }: { text: string }) {
  const parts: ReactNode[] = text
    .trim()
    .split(/\[([^\]]*)\]/)
    .map((s, i) => (i % 2 ? <mark key={i}>{s}</mark> : s))
  return <p className="snippet">{parts}</p>
}

export function Documents({
  channel,
  kinds,
  version,
  openDocument,
  openChannel,
}: {
  channel: string
  kinds: Map<string, Kind>
  /** Bumped when posts change: load again. */
  version: number
  openDocument: (d: Doc) => void
  openChannel: (name: string) => void
}) {
  const [q, setQ] = useState('')
  const [query, setQuery] = useState('') // q, once typing pauses
  const [author, setAuthor] = useState('')
  const [tag, setTag] = useState('')
  const [allVersions, setAllVersions] = useState(false)
  const [everywhere, setEverywhere] = useState(false)
  const [range, setRange] = useState<Range | null>(null)
  const [list, setList] = useState<DocList | null>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    const h = setTimeout(() => setQuery(q.trim()), 300)
    return () => clearTimeout(h)
  }, [q])

  useEffect(() => {
    let gone = false
    setError(null)
    api
      .documents({
        channel: everywhere ? undefined : channel,
        q: query || undefined,
        author: author || undefined,
        tag: tag.trim().replace(/^#/, '') || undefined,
        versions: allVersions ? 'all' : undefined,
        from: range ? dateOf(range.from).toISOString() : undefined,
        to: range ? dateOf(nextDay(range.to)).toISOString() : undefined,
      })
      .then((r) => !gone && setList(r))
      .catch((e: ApiError) => !gone && setError(e.message))
    return () => {
      gone = true
    }
  }, [channel, everywhere, query, author, tag, allVersions, range, version])

  const people = [...kinds.keys()].sort()
  const filtered = !!(query || author || tag.trim() || range)

  return (
    <div className="documents">
      <div className="documents-main">
        <form className="doc-filters" role="search" onSubmit={(e) => e.preventDefault()}>
          <input
            type="search"
            value={q}
            onChange={(e) => setQ(e.target.value)}
            placeholder={everywhere ? t('Search the documents of every channel') : t('Search the documents of {channel}', { channel })}
            aria-label={t('Search documents')}
          />
          <select value={author} onChange={(e) => setAuthor(e.target.value)} aria-label={t('Versions by')}>
            <option value="">{t('Anyone')}</option>
            {people.map((p) => (
              <option key={p} value={p}>
                {p}
              </option>
            ))}
          </select>
          <input
            className="tag-filter"
            value={tag}
            onChange={(e) => setTag(e.target.value)}
            placeholder={t('#tag')}
            aria-label={t('Tag')}
          />
          <label className="check">
            <input type="checkbox" checked={allVersions} onChange={(e) => setAllVersions(e.target.checked)} />
            {t('Search earlier versions too')}
          </label>
          <label className="check">
            <input type="checkbox" checked={everywhere} onChange={(e) => setEverywhere(e.target.checked)} />
            {t('Every channel')}
          </label>
        </form>
        {range && (
          <p className="doc-range">
            {range.from === range.to
              ? t('Published on {day}', { day: dateOf(range.from).toLocaleDateString(locale(), { dateStyle: 'medium' }) })
              : t('Published from {from} to {to}', {
                  from: dateOf(range.from).toLocaleDateString(locale(), { dateStyle: 'medium' }),
                  to: dateOf(range.to).toLocaleDateString(locale(), { dateStyle: 'medium' }),
                })}{' '}
            <button className="quiet" onClick={() => setRange(null)}>
              {t('Any date')}
            </button>
          </p>
        )}
        {error && (
          <p role="alert" className="error">
            {error}
          </p>
        )}
        {list && (
          <p className="hint doc-count" aria-live="polite">
            {plural(list.total, '{n} document', '{n} documents')}
          </p>
        )}
        {list && list.documents.length === 0 && (
          <p className="hint">
            {filtered
              ? t('No document matches.')
              : t('No documents yet. Every file attached to a post is one; a post can publish a new version of it.')}
          </p>
        )}
        <ul className="doc-list">
          {list?.documents.map((d) => (
            <DocItem key={d.id} d={d} showChannel={everywhere} open={() => openDocument(d)} openChannel={openChannel} />
          ))}
        </ul>
      </div>
      <Calendar activity={list?.activity ?? []} range={range} onRange={setRange} />
    </div>
  )
}

export function DocItem({
  d,
  showChannel,
  open,
  openChannel,
  label = (name) => name,
}: {
  d: Doc
  showChannel: boolean
  open: () => void
  openChannel: (name: string) => void
  /** The name a channel is shown by (D24). */
  label?: (name: string) => string
}) {
  return (
    <li className="doc-item">
      <div className="doc-line">
        <button className={`doc-name file ${d.kind === 'markdown' ? 'md' : d.kind}`} onClick={open}>
          {d.name}
        </button>
        {d.count > 1 && <span className="badge">{t('v{n}', { n: d.count })}</span>}
        {d.current.removed && <span className="badge">{t('deleted')}</span>}
        {showChannel && (
          <button className="quiet in-channel" onClick={() => openChannel(d.channel)}>
            {label(d.channel)}
          </button>
        )}
        <span className="spacer" />
        {d.updated && (
          <span className="hint">
            {d.updated_by && `${d.updated_by}, `}
            <time dateTime={d.updated} title={full(d.updated)}>
              {when(d.updated)}
            </time>
          </span>
        )}
      </div>
      {d.summary && <p className="summary">{d.summary}</p>}
      {d.match && d.match.snippet && (
        <div className="doc-match">
          {d.match.version !== undefined && d.match.version !== d.count && (
            <span className="hint">{t('In version {n}:', { n: d.match.version })} </span>
          )}
          <Snippet text={d.match.snippet} />
        </div>
      )}
      {d.tags.length > 0 && (
        <ul className="tags" aria-label={t('Tags')}>
          {d.tags.map((tag) => (
            <li key={tag}>#{tag}</li>
          ))}
        </ul>
      )}
    </li>
  )
}

/** A month at a time, Monday first. Days are shaded by the versions published on them; a click
 * picks a day, a drag (or a shift-click) a span of days. */
function Calendar({
  activity,
  range,
  onRange,
}: {
  activity: string[]
  range: Range | null
  onRange: (r: Range | null) => void
}) {
  const counts = useMemo(() => {
    const m = new Map<Day, number>()
    for (const iso of activity) {
      const d = new Date(iso)
      if (!Number.isNaN(d.getTime())) m.set(dayOf(d), (m.get(dayOf(d)) ?? 0) + 1)
    }
    return m
  }, [activity])
  const latest = useMemo(() => [...counts.keys()].sort().pop(), [counts])
  const [month, setMonth] = useState<Date>(() => {
    const d = new Date()
    return new Date(d.getFullYear(), d.getMonth(), 1)
  })
  // Show the month of the latest version the first time there is one.
  const placed = useRef(false)
  useEffect(() => {
    if (placed.current || !latest) return
    placed.current = true
    const d = dateOf(latest)
    setMonth(new Date(d.getFullYear(), d.getMonth(), 1))
  }, [latest])

  const drag = useRef<Day | null>(null)
  const [hover, setHover] = useState<Range | null>(null)
  const span = (a: Day, b: Day): Range => (a <= b ? { from: a, to: b } : { from: b, to: a })
  const shown = hover ?? range

  const first = new Date(month)
  const lead = (first.getDay() + 6) % 7 // Monday first
  const days = new Date(month.getFullYear(), month.getMonth() + 1, 0).getDate()
  const cells: (Day | null)[] = [
    ...Array<null>(lead).fill(null),
    ...Array.from({ length: days }, (_, i) => dayOf(new Date(month.getFullYear(), month.getMonth(), i + 1))),
  ]
  const weekdays = Array.from({ length: 7 }, (_, i) =>
    new Date(2024, 0, 1 + i).toLocaleDateString(locale(), { weekday: 'narrow' }),
  )
  const today = dayOf(new Date())
  const level = (n: number) => (n === 0 ? 0 : n === 1 ? 1 : n <= 3 ? 2 : n <= 6 ? 3 : 4)
  const inMonth = [...counts].filter(([d]) => d.startsWith(dayOf(month).slice(0, 7))).reduce((a, [, n]) => a + n, 0)
  const shift = (n: number) => setMonth(new Date(month.getFullYear(), month.getMonth() + n, 1))

  const finish = (d: Day, extend: boolean) => {
    const from = drag.current
    drag.current = null
    setHover(null)
    if (extend && range) return onRange(span(range.from, d))
    if (!from) return
    const r = span(from, d)
    // A click on the only day chosen clears it.
    if (range && r.from === r.to && range.from === r.from && range.to === r.to) onRange(null)
    else onRange(r)
  }

  return (
    <aside className="calendar" aria-label={t('Calendar of published versions')}>
      <header>
        <button className="quiet" onClick={() => shift(-1)} aria-label={t('Previous month')}>
          ‹
        </button>
        <h3>{month.toLocaleDateString(locale(), { month: 'long', year: 'numeric' })}</h3>
        <button className="quiet" onClick={() => shift(1)} aria-label={t('Next month')}>
          ›
        </button>
      </header>
      <div className="cal-grid" role="grid" onPointerLeave={() => drag.current && setHover(null)}>
        {weekdays.map((w, i) => (
          <span key={`w${i}`} className="cal-weekday" aria-hidden="true">
            {w}
          </span>
        ))}
        {cells.map((d, i) => {
          if (!d) return <span key={`e${i}`} />
          const n = counts.get(d) ?? 0
          const chosen = shown && d >= shown.from && d <= shown.to
          const label = `${dateOf(d).toLocaleDateString(locale(), { dateStyle: 'long' })}: ${plural(n, '{n} version', '{n} versions')}`
          return (
            <button
              key={d}
              className={`cal-day l${level(n)}${chosen ? ' chosen' : ''}${d === today ? ' today' : ''}`}
              title={label}
              aria-label={label}
              aria-pressed={!!chosen}
              onPointerDown={(e) => {
                if (e.button !== 0 || e.shiftKey) return
                drag.current = d
                setHover(span(d, d))
              }}
              onPointerEnter={() => drag.current && setHover(span(drag.current, d))}
              onPointerUp={(e) => finish(d, e.shiftKey)}
              onKeyDown={(e) => {
                if (e.key === 'Enter' || e.key === ' ') {
                  e.preventDefault()
                  drag.current = d
                  finish(d, e.shiftKey)
                }
              }}
            >
              {Number(d.slice(8))}
            </button>
          )
        })}
      </div>
      <p className="hint">
        {plural(inMonth, '{n} version published this month', '{n} versions published this month')}
      </p>
      <p className="hint cal-help">{t('Click a day, or drag across days, to see what was published then.')}</p>
      <div className="cal-legend" aria-hidden="true">
        <span>{t('fewer')}</span>
        {[1, 2, 3, 4].map((l) => (
          <span key={l} className={`cal-swatch l${l}`} />
        ))}
        <span>{t('more')}</span>
      </div>
    </aside>
  )
}
