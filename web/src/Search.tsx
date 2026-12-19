// Searching the vault from one box: posts, scratchpad entries, wiki pages, channel descriptions
// and the text of Markdown documents, ranked together, then every attached file found by its name. The query
// is in the address (/search?q=…), so a search can be shared, reloaded and gone back to.
import { useEffect, useRef, useState } from 'react'
import { api, ApiError, type Kind, type SearchList, type SearchResult } from './api'
import { DocItem, Snippet } from './Documents'
import { Author } from './Post'
import { plural, t } from './i18n'
import { go, searchUrl } from './route'
import { full, when } from './time'

type Filter = SearchResult['kind'] | 'all'

export interface SearchActions {
  openPost: (id: string) => void
  openDocument: (id: string) => void
  openScratchpad: (channel: string) => void
  openChannel: (channel: string) => void
  openWiki: (channel: string, page: string) => void
  openProfile: (handle: string) => void
}

export function Search({
  q,
  channel,
  channels,
  label,
  kinds,
  actions,
}: {
  q: string
  channel: string
  channels: string[]
  label: (name: string) => string
  kinds: Map<string, Kind>
  actions: SearchActions
}) {
  const [text, setText] = useState(q)
  const [list, setList] = useState<SearchList | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [filter, setFilter] = useState<Filter>('all')
  const [busy, setBusy] = useState(false)
  const input = useRef<HTMLInputElement>(null)

  useEffect(() => input.current?.focus(), [])
  // Back and forward: the box shows the address's query (unless it is what is being typed).
  const [seen, setSeen] = useState(q)
  if (seen !== q) {
    setSeen(q)
    if (q.trim() !== text.trim()) setText(q)
  }
  // Typing updates the address once it pauses; the address drives the search.
  useEffect(() => {
    if (text.trim() === q.trim()) return
    const h = setTimeout(() => go(searchUrl(text.trim(), channel), true), 300)
    return () => clearTimeout(h)
  }, [text, q, channel])

  useEffect(() => {
    if (!q.trim()) return
    let gone = false
    setBusy(true)
    api
      .search(q, channel || undefined)
      .then((r) => {
        if (gone) return
        setList(r)
        setError(null)
      })
      .catch((e: ApiError) => !gone && setError(e.message))
      .finally(() => !gone && setBusy(false))
    return () => {
      gone = true
    }
  }, [q, channel])

  const counts = new Map<Filter, number>([['all', list?.results.length ?? 0]])
  for (const r of list?.results ?? []) counts.set(r.kind, (counts.get(r.kind) ?? 0) + 1)
  // A kind the new results have none of: all of them.
  const kind: Filter = counts.get(filter) ? filter : 'all'
  const shown = (list?.results ?? []).filter((r) => kind === 'all' || r.kind === kind)
  const filters: [Filter, string][] = [
    ['all', t('All')],
    ['post', t('Posts')],
    ['document', t('Documents')],
    ['scratchpad', t('Scratchpads')],
    ['wiki', t('Wiki pages')],
    ['channel', t('Channels')],
  ]

  return (
    <div className="search-view" aria-busy={busy}>
      <div className="search-main">
        <form
          className="search-form"
          role="search"
          onSubmit={(e) => {
            e.preventDefault()
            go(searchUrl(text.trim(), channel), true)
          }}
        >
          <input
            ref={input}
            type="search"
            value={text}
            onChange={(e) => setText(e.target.value)}
            placeholder={t('Search posts, scratchpads, documents and file names')}
            aria-label={t('Search the vault')}
          />
          <select
            value={channel}
            onChange={(e) => go(searchUrl(text.trim(), e.target.value), true)}
            aria-label={t('Where to search')}
          >
            <option value="">{t('Every channel')}</option>
            {channels.map((c) => (
              <option key={c} value={c}>
                {label(c)}
              </option>
            ))}
          </select>
        </form>
        {!q.trim() && (
          <p className="hint">
            {t('Words find their other forms too. Use "quotes" for a phrase, OR between alternatives, -word to leave a word out, and word* for words that start with it. Files of any kind are found by their names.')}
          </p>
        )}
        {error && q.trim() && (
          <p role="alert" className="error">
            {error}
          </p>
        )}
        {list && q.trim() && (
          <>
            <div className="search-kinds" role="group" aria-label={t('Show')}>
              {filters.map(([k, name]) =>
                k === 'all' || counts.get(k) ? (
                  <button
                    key={k}
                    className="quiet"
                    aria-pressed={kind === k}
                    onClick={() => setFilter(k)}
                  >
                    {name} <span className="count">{counts.get(k) ?? 0}</span>
                  </button>
                ) : null,
              )}
            </div>
            <p className="hint" aria-live="polite">
              {list.total > list.results.length
                ? t('The best {n} of {total} results', { n: list.results.length, total: list.total })
                : plural(list.total, '{n} result', '{n} results')}
            </p>
          </>
        )}
        {list && q.trim() && list.results.length === 0 && (
          <div className="hint">
            <p>{t('Nothing matches.')}</p>
            {list.suggestions.length > 0 && (
              <p>
                {t('Try:')}{' '}
                {list.suggestions.map((s, i) => (
                  <span key={s}>
                    {i > 0 && ', '}
                    <button className="link" onClick={() => go(searchUrl(s, channel))}>
                      {s}
                    </button>
                  </span>
                ))}
              </p>
            )}
          </div>
        )}
        <ul className="doc-list search-results">
          {shown.map((r) => (
            <Result key={key(r)} r={r} label={label} kinds={kinds} actions={actions} />
          ))}
        </ul>
      </div>
    </div>
  )
}

function key(r: SearchResult): string {
  switch (r.kind) {
    case 'post':
      return `post:${r.post.id}`
    case 'document':
      return `document:${r.document.id}`
    case 'scratchpad':
      return `scratchpad:${r.channel}/${r.author}`
    case 'channel':
      return `channel:${r.channel}`
    case 'wiki':
      return `wiki:${r.channel}/${r.page}`
  }
}

function Result({
  r,
  label,
  kinds,
  actions,
}: {
  r: SearchResult
  label: (name: string) => string
  kinds: Map<string, Kind>
  actions: SearchActions
}) {
  const inChannel = (ch: string) => (
    <button className="quiet in-channel" onClick={() => actions.openChannel(ch)}>
      {label(ch)}
    </button>
  )
  switch (r.kind) {
    case 'document':
      return (
        <DocItem
          d={r.document}
          showChannel
          open={() => actions.openDocument(r.document.id)}
          openChannel={actions.openChannel}
          label={label}
        />
      )
    case 'post': {
      const p = r.post
      return (
        <li className="doc-item search-item">
          <div className="doc-line">
            <span className="badge">{t('Post')}</span>
            <button className="doc-name result-name" onClick={() => actions.openPost(p.id)}>
              {p.summary || t('A post in {channel}', { channel: label(p.channel) })}
            </button>
            {inChannel(p.channel)}
            <span className="spacer" />
            <span className="hint">
              <Author handle={p.author} kind={kinds.get(p.author)} onOpen={() => actions.openProfile(p.author)} />
              {', '}
              <time dateTime={p.published} title={full(p.published)}>
                {when(p.published)}
              </time>
            </span>
          </div>
          <Found m={r.match} />
          {p.tags.length > 0 && (
            <ul className="tags" aria-label={t('Tags')}>
              {p.tags.map((tag) => (
                <li key={tag}>#{tag}</li>
              ))}
            </ul>
          )}
        </li>
      )
    }
    case 'scratchpad':
      return (
        <li className="doc-item search-item">
          <div className="doc-line">
            <span className="badge">{t('Scratchpad')}</span>
            <button className="doc-name result-name" onClick={() => actions.openScratchpad(r.channel)}>
              {r.match.heading || t('Scratchpad of {author}', { author: r.author })}
            </button>
            {inChannel(r.channel)}
            <span className="spacer" />
            <span className="hint">
              <Author handle={r.author} kind={kinds.get(r.author)} onOpen={() => actions.openProfile(r.author)} />
            </span>
          </div>
          <Found m={r.match} heading={false} />
        </li>
      )
    case 'wiki':
      return (
        <li className="doc-item search-item">
          <div className="doc-line">
            <span className="badge">{t('Wiki')}</span>
            <button className="doc-name result-name" onClick={() => actions.openWiki(r.channel, r.page)}>
              {r.page}
            </button>
            {inChannel(r.channel)}
          </div>
          <Found m={r.match} />
        </li>
      )
    case 'channel':
      return (
        <li className="doc-item search-item">
          <div className="doc-line">
            <span className="badge">{t('Channel')}</span>
            <button className="doc-name result-name" onClick={() => actions.openChannel(r.channel)}>
              {label(r.channel)}
            </button>
          </div>
          <Found m={r.match} />
        </li>
      )
  }
}

/** Where it matched: the section's heading, and the words. */
function Found({ m, heading = true }: { m: { heading: string; snippet: string }; heading?: boolean }) {
  if (!m.snippet.trim()) return null
  return (
    <div className="doc-match">
      {heading && m.heading && <span className="hint">{m.heading}: </span>}
      <Snippet text={m.snippet} />
    </div>
  )
}
