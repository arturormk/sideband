// A channel's wiki (D26): pages of Markdown that anyone edits in place, the channel's
// maintained reference. Pages link to each other as `[[./Page]]`; a link to a page not written
// yet offers to make it. Each save keeps the page as it was, so its history shows who changed
// what, and any version can be compared or brought back; arrows above the page step through them. A page is retitled (every link to it
// follows) or deleted, its history kept or deleted for good.
import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent, type KeyboardEvent } from 'react'
import { api, ApiError, wikiPageOf, type WikiHistory, type WikiList, type WikiPage } from './api'
import { DiffLines, MAX_LINES, diffLines } from './Diff'
import { SplitEditor } from './Editor'
import { Html, type Opener } from './Html'
import { InsertDocument, insertDocument } from './InsertDocument'
import { IconButton } from './Icons'
import { plural, t } from './i18n'
import { dated, full, when } from './time'

export const HOME = 'Home'

type Mode =
  /** `at`: an earlier version, by number; without it, the page as it is now. */
  | { m: 'view'; at?: number }
  | { m: 'edit'; text: string; revision: string | null; note?: string; theirs?: string }
  | { m: 'pages' }
  | { m: 'history' }
  | { m: 'retitle' }
  | { m: 'delete' }

/** The page as loaded: there, not there (perhaps deleted with its history kept), or failed. */
type Loaded = { page: WikiPage } | { missing: true; deleted: boolean } | { error: string } | null

/** What the server refuses in a page's name (names.rs, check_page). */
function nameProblem(name: string): string | null {
  const n = [...name].length
  if (n < 1 || n > 100 || name !== name.trim() || name.startsWith('.') || name.endsWith('.') || /[[\]#^|\\/:*"<>?\p{Cc}]/u.test(name))
    return t('A page name is 1 to 100 characters, without [ ] # ^ | \\ / : * " < > ? or a leading dot, a trailing dot or spaces at either end.')
  return null
}

/** A line of a page's history (`history.md`, written by the server in English), in words. */
function said(what: string): string {
  let m = /^saved v(\d+)$/.exec(what)
  if (m) return t('saved version {n}', { n: m[1] })
  m = /^retitled "(.*)" to "(.*)"$/.exec(what)
  if (m) return t('retitled it from “{from}” to “{to}”', { from: m[1], to: m[2] })
  m = /^deleted, v(\d+) kept$/.exec(what)
  if (m) return t('deleted it, keeping version {n}', { n: m[1] })
  return what
}

export function Wiki({
  channel,
  archived,
  page,
  onPage,
  version,
  open,
}: {
  channel: string
  archived: boolean
  /** The page shown, by name. */
  page: string
  onPage: (page: string) => void
  /** Changes when the channel's wiki changes. */
  version: number
  open: Opener
}) {
  // What is being done, and what was loaded, each for the page it belongs to: another page
  // starts as it is, viewed, unless it was opened to be edited (a new page).
  const [doing, setDoing] = useState<{ page: string; mode: Mode }>({ page, mode: { m: 'view' } })
  const mode: Mode = doing.page === page ? doing.mode : { m: 'view' }
  const setMode = useCallback((m: Mode, forPage?: string) => setDoing({ page: forPage ?? page, mode: m }), [page])
  const [got, setGot] = useState<{ page: string; loaded: Loaded }>({ page, loaded: null })
  const loaded: Loaded = got.page === page ? got.loaded : null
  const setLoaded = useCallback((l: Loaded, forPage?: string) => setGot({ page: forPage ?? page, loaded: l }), [page])
  const [problem, setProblem] = useState<{ page: string; text: string } | null>(null)

  const load = useCallback(() => {
    let gone = false
    // The list first: a page that isn't there is no failed request (perhaps it was deleted,
    // its history kept).
    api
      .wiki(channel)
      .then(async (l) => {
        if (!l.pages.some((p) => p.name === page)) {
          if (!gone) setLoaded({ missing: true, deleted: l.deleted.includes(page) })
          return
        }
        const p = await api.wikiPage(channel, page)
        if (!gone) setLoaded({ page: p })
      })
      .catch((e: ApiError) => {
        if (gone) return
        if (e.status === 404) setLoaded({ missing: true, deleted: false })
        else setLoaded({ error: e.message })
      })
    return () => {
      gone = true
    }
  }, [channel, page, setLoaded])
  useEffect(load, [load, version])

  // Links between pages stay in the wiki; other notes open as they would anywhere.
  const go = useCallback(
    (name: string) => {
      setMode({ m: 'view' }, name)
      onPage(name)
    },
    [onPage, setMode],
  )
  const opener = useMemo<Opener>(
    () => ({
      ...open,
      note: (path) => {
        const w = wikiPageOf(path)
        if (w && w.channel === channel) go(w.page)
        else open.note(path)
      },
      missing: (path) => {
        const w = wikiPageOf(path)
        if (w && w.channel === channel) go(w.page)
      },
    }),
    [open, channel, go],
  )

  const current = loaded && 'page' in loaded ? loaded.page : null
  const missing = loaded && 'missing' in loaded ? loaded : null
  const past = mode.m === 'view' && mode.at !== undefined
  const startEdit = () => {
    setProblem(null)
    setMode({ m: 'edit', text: current?.text ?? '', revision: current?.revision ?? null })
  }

  return (
    <div className="wiki">
      <div className="wiki-bar">
        <IconButton icon="home" label={t('Home')} aria-pressed={page === HOME && mode.m !== 'pages'} onClick={() => go(HOME)} />
        <IconButton icon="list" label={t('All pages')} aria-pressed={mode.m === 'pages'} onClick={() => setMode(mode.m === 'pages' ? { m: 'view' } : { m: 'pages' })} />
        <h3 className="wiki-title">{mode.m === 'pages' ? t('All pages') : page}</h3>
        {mode.m !== 'pages' && current && (
          <span className="wiki-actions">
            {!archived && mode.m !== 'edit' && (
              <button
                className="quiet"
                onClick={startEdit}
                disabled={past}
                title={past ? t('Go to the latest version to edit the page.') : undefined}
              >
                {t('Edit')}
              </button>
            )}
            <button className="quiet" aria-pressed={mode.m === 'history'} onClick={() => setMode(mode.m === 'history' ? { m: 'view' } : { m: 'history' })}>
              {t('History')}
            </button>
            {!archived && page !== HOME && (
              <button className="quiet" aria-pressed={mode.m === 'retitle'} onClick={() => setMode(mode.m === 'retitle' ? { m: 'view' } : { m: 'retitle' })}>
                {t('Retitle')}
              </button>
            )}
            <button className="quiet" aria-pressed={mode.m === 'delete'} onClick={() => setMode(mode.m === 'delete' ? { m: 'view' } : { m: 'delete' })}>
              {t('Delete')}
            </button>
          </span>
        )}
      </div>
      {problem?.page === page && <p role="alert" className="error">{problem.text}</p>}

      {mode.m === 'pages' && <Pages channel={channel} version={version} archived={archived} onPage={go} onNew={(name) => {
        setMode({ m: 'edit', text: '', revision: null }, name)
        onPage(name)
      }} />}

      {mode.m === 'view' && (
        <>
          {!loaded && <div aria-busy="true" />}
          {loaded && 'error' in loaded && <p role="alert" className="error">{loaded.error}</p>}
          {current && (
            <PageInTime
              key={page}
              channel={channel}
              current={current}
              version={version}
              at={mode.at}
              onAt={(at) => setMode({ m: 'view', at })}
              open={opener}
            />
          )}
          {missing && (
            <div className="wiki-missing">
              <p>
                {page === HOME
                  ? t('This channel’s wiki has no Home page yet: the page its wiki opens with.')
                  : missing.deleted
                    ? t('“{page}” was deleted; its history is kept.', { page })
                    : t('There is no page “{page}” yet.', { page })}
              </p>
              <p className="hint">
                {t('Pages link to each other as [[./Page name]]. A link to a page not written yet offers to make it.')}
              </p>
              <div className="entry-actions">
                {missing.deleted && (
                  <button className="quiet" onClick={() => setMode({ m: 'history' })}>
                    {t('History')}
                  </button>
                )}
                {!archived && (
                  <button onClick={startEdit}>{missing.deleted ? t('Make it again') : t('Make this page')}</button>
                )}
              </div>
            </div>
          )}
        </>
      )}

      {mode.m === 'edit' && (
        <EditPage
          channel={channel}
          page={page}
          mode={mode}
          open={opener}
          onMode={setMode}
          onSaved={(p) => {
            setLoaded({ page: p })
            setMode({ m: 'view' })
          }}
        />
      )}

      {mode.m === 'history' && (
        <History
          channel={channel}
          page={page}
          current={current}
          version={version}
          archived={archived}
          open={opener}
          onRestore={(text) => setMode({ m: 'edit', text, revision: current?.revision ?? null, note: t('An earlier version, to save as the page now.') })}
        />
      )}

      {mode.m === 'retitle' && current && (
        <Retitle
          channel={channel}
          page={current}
          onDone={(p) => {
            if (p.warning) setProblem({ page: p.name, text: p.warning })
            setLoaded({ page: p }, p.name)
            go(p.name)
          }}
        />
      )}

      {mode.m === 'delete' && current && (
        <DeletePage
          channel={channel}
          page={current}
          onDone={() => {
            setMode({ m: 'view' })
            load()
          }}
        />
      )}
    </div>
  )
}

/** The page now or as it was: arrows through its versions, and when the one shown was saved. */
function PageInTime({
  channel,
  current,
  version,
  at,
  onAt,
  open,
}: {
  channel: string
  current: WikiPage
  /** Changes when the channel's wiki changes. */
  version: number
  /** The earlier version shown; undefined: the page now. */
  at: number | undefined
  onAt: (at: number | undefined) => void
  open: Opener
}) {
  const [h, setH] = useState<WikiHistory | null>(null)
  const [error, setError] = useState<string | null>(null)
  // The last earlier version loaded: it stays up while the next one loads.
  const [old, setOld] = useState<{ n: number; text: string; html: string } | null>(null)
  const name = current.name
  useEffect(() => {
    let gone = false
    api
      .pageHistory(channel, name)
      .then((x) => {
        if (!gone) setH(x)
      })
      .catch((e: ApiError) => {
        if (!gone) setError(e.message)
      })
    return () => {
      gone = true
    }
  }, [channel, name, version])
  useEffect(() => {
    setError(null)
    if (at === undefined) return setOld(null)
    let gone = false
    api
      .pageVersion(channel, name, at)
      .then((v) => {
        if (!gone) setOld({ n: at, text: v.text, html: v.html })
      })
      .catch((e: ApiError) => {
        if (!gone) setError(e.message)
      })
    return () => {
      gone = true
    }
  }, [channel, name, at])

  const now = current.version
  const n = at ?? now
  // Newest first, as the server lists them.
  const kept = h ? h.versions.map((v) => v.version).filter((v) => v < now) : []
  const earlier = kept.find((v) => v < n)
  const later = kept.findLast((v) => v > n)
  const saved = h?.history.find((l) => l.what === `saved v${n}`)
  const loading = at !== undefined && old?.n !== at
  const shown = at === undefined ? current : (old ?? current)
  return (
    <>
      <div className={`wiki-time${at === undefined ? '' : ' past'}`} role="group" aria-label={t('Versions')}>
        {/* The arrows come first and never move, so they can be pressed repeatedly. */}
        <IconButton icon="earlier" label={t('Earlier version')} disabled={earlier === undefined} onClick={() => onAt(earlier)} />
        <IconButton icon="later" label={t('Later version')} disabled={at === undefined} onClick={() => onAt(later)} />
        <IconButton icon="latest" label={t('Latest version')} disabled={at === undefined} onClick={() => onAt(undefined)} />
        <p role="status">
          {saved ? (
            <>
              <time dateTime={saved.at} title={full(saved.at)}>
                {dated(saved.at)}
              </time>
              {` · ${saved.by}`}
            </>
          ) : (
            h && t('Date not recorded')
          )}
          {h && ' · '}
          {at === undefined ? t('version {n}, the latest', { n }) : t('version {n} of {count}', { n, count: now })}
        </p>
      </div>
      {error && <p role="alert" className="error">{error}</p>}
      {!(error && loading) && (
        <div className="wiki-shown" aria-busy={loading || undefined}>
          <Html html={shown.html} open={open} className="wiki-page" />
          {shown.text.trim() === '' && <p className="hint">{t('This page is empty.')}</p>}
        </div>
      )}
    </>
  )
}

function EditPage({
  channel,
  page,
  mode,
  open,
  onMode,
  onSaved,
}: {
  channel: string
  page: string
  mode: Extract<Mode, { m: 'edit' }>
  open: Opener
  onMode: (m: Mode) => void
  onSaved: (p: WikiPage) => void
}) {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const set = (text: string) => onMode({ ...mode, text })
  const [inserting, setInserting] = useState(false)
  const area = useRef<HTMLTextAreaElement>(null)
  // The source the caret was placed in: it is another one after a look at the preview alone.
  const placed = useRef<EventTarget | null>(null)

  const save = async () => {
    if (busy) return
    if (mode.revision === null) {
      const bad = nameProblem(page)
      if (bad) return setError(bad)
    }
    setBusy(true)
    setError(null)
    try {
      onSaved(await api.savePage(channel, page, mode.text, mode.revision))
    } catch (err) {
      const x = err as ApiError
      const cur = x.extra.current as WikiPage | undefined
      if ((x.kind === 'page_changed' || x.kind === 'page_exists') && cur) {
        // Saved meanwhile by someone else: your text stays; saving again replaces theirs.
        onMode({
          ...mode,
          revision: cur.revision,
          theirs: cur.text,
          note: t('Someone saved this page since you opened it. Your text is still here, and theirs is below: saving now replaces theirs.'),
        })
      } else if (x.kind === 'page_gone') {
        onMode({ ...mode, revision: null, theirs: undefined, note: t('The page was deleted or retitled meanwhile. Saving makes it again under this name.') })
      } else setError(x.message)
    } finally {
      setBusy(false)
    }
  }
  const keys = (e: KeyboardEvent) => {
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
      e.preventDefault()
      void save()
    }
  }
  return (
    <div className="wiki-edit" onFocus={(e) => {
        const on: EventTarget = e.target
        if (on === area.current) placed.current = on
      }}>
      {mode.note && <p role="status" className="notice">{mode.note}</p>}
      <SplitEditor
        value={mode.text}
        onChange={set}
        channel={channel}
        open={open}
        wiki
        label={t('The page, in Markdown')}
        placeholder={t('Markdown. Link other pages as [[./Page name]].')}
        onKeyDown={keys}
        textRef={area}
        tools={
          <button type="button" className="quiet" onClick={() => setInserting(true)}>
            {t('Insert document')}
          </button>
        }
      />
      {inserting && (
        <InsertDocument
          channel={channel}
          onPick={(d, as) => {
            setInserting(false)
            if (area.current) insertDocument(area.current, d, as, placed.current === area.current)
          }}
          onClose={() => setInserting(false)}
        />
      )}
      {mode.theirs !== undefined && (
        <details className="wiki-theirs">
          <summary>{t('Their version')}</summary>
          <pre>{mode.theirs}</pre>
        </details>
      )}
      {error && <p role="alert" className="error">{error}</p>}
      <div className="entry-actions">
        <button className="quiet" onClick={() => onMode({ m: 'view' })} disabled={busy}>
          {t('Cancel')}
        </button>
        <button onClick={() => void save()} disabled={busy} title={t('Ctrl+Enter')}>
          {mode.revision === null ? t('Make the page') : t('Save')}
        </button>
      </div>
    </div>
  )
}

function Pages({
  channel,
  version,
  archived,
  onPage,
  onNew,
}: {
  channel: string
  version: number
  archived: boolean
  onPage: (page: string) => void
  onNew: (page: string) => void
}) {
  const [list, setList] = useState<WikiList | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [name, setName] = useState('')
  const [bad, setBad] = useState<string | null>(null)
  useEffect(() => {
    api
      .wiki(channel)
      .then((l) => {
        setList(l)
        setError(null)
      })
      .catch((e: ApiError) => setError(e.message))
  }, [channel, version])

  const make = (e: FormEvent) => {
    e.preventDefault()
    const n = name.trim()
    const problem = nameProblem(n)
    const taken = list?.pages.find((p) => p.name.toLowerCase() === n.toLowerCase())
    if (problem) return setBad(problem)
    if (taken) return onPage(taken.name)
    onNew(n)
  }
  if (error) return <p role="alert" className="error">{error}</p>
  if (!list) return <div aria-busy="true" />
  return (
    <div className="wiki-pages">
      {list.pages.length === 0 ? (
        <p className="hint">{t('No pages yet.')}</p>
      ) : (
        <ul className="wiki-list">
          {list.pages.map((p) => (
            <li key={p.name}>
              <button className="quiet doc-name" onClick={() => onPage(p.name)}>
                {p.name}
              </button>
              <time className="hint" dateTime={p.modified} title={full(p.modified)}>
                {when(p.modified)}
              </time>
            </li>
          ))}
        </ul>
      )}
      {!archived && (
        <form className="wiki-new" onSubmit={make}>
          <input
            value={name}
            onChange={(e) => {
              setName(e.target.value)
              setBad(null)
            }}
            placeholder={t('New page name')}
            aria-label={t('New page name')}
          />
          <button type="submit" disabled={!name.trim()}>
            {t('New page')}
          </button>
        </form>
      )}
      {bad && <p role="alert" className="error">{bad}</p>}
      {list.deleted.length > 0 && (
        <section aria-label={t('Deleted pages')}>
          <h4>{t('Deleted, their history kept')}</h4>
          <ul className="wiki-list">
            {list.deleted.map((n) => (
              <li key={n}>
                <button className="quiet doc-name" onClick={() => onPage(n)}>
                  {n}
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  )
}

function History({
  channel,
  page,
  current,
  version,
  archived,
  open,
  onRestore,
}: {
  channel: string
  page: string
  current: WikiPage | null
  version: number
  archived: boolean
  open: Opener
  onRestore: (text: string) => void
}) {
  const [h, setH] = useState<WikiHistory | null>(null)
  const [error, setError] = useState<string | null>(null)
  // A kept version shown, or compared with the page now.
  const [shown, setShown] = useState<{ n: number; text: string; html: string; compare: boolean } | null>(null)
  useEffect(() => {
    api
      .pageHistory(channel, page)
      .then((x) => {
        setH(x)
        setError(null)
      })
      .catch((e: ApiError) => setError(e.message))
  }, [channel, page, version])

  const show = (n: number, compare: boolean) =>
    api
      .pageVersion(channel, page, n)
      .then((v) => setShown({ n, text: v.text, html: v.html, compare }))
      .catch((e: ApiError) => setError(e.message))

  if (error) return <p role="alert" className="error">{error}</p>
  if (!h) return <div aria-busy="true" />
  const lines = (a: string, b: string) => {
    const la = a.split('\n')
    const lb = b.split('\n')
    return la.length > MAX_LINES || lb.length > MAX_LINES ? null : diffLines(la, lb)
  }
  return (
    <div className="wiki-history">
      {current && <p className="hint">{t('The page now is version {n}.', { n: current.version })}</p>}
      {h.versions.length === 0 ? (
        <p className="hint">{t('No earlier versions.')}</p>
      ) : (
        <ul className="wiki-list">
          {h.versions.map((v) => (
            <li key={v.version}>
              <span>{t('Version {n}', { n: v.version })}</span>
              <span className="spacer" />
              <button className="quiet" aria-pressed={shown?.n === v.version && !shown.compare} onClick={() => void show(v.version, false)}>
                {t('Show')}
              </button>
              {current && (
                <button className="quiet" aria-pressed={shown?.n === v.version && shown.compare} onClick={() => void show(v.version, true)}>
                  {t('Compare with now')}
                </button>
              )}
            </li>
          ))}
        </ul>
      )}
      {shown && (
        <section className="wiki-version" aria-label={t('Version {n}', { n: shown.n })}>
          {shown.compare && current ? (
            (() => {
              const d = lines(shown.text, current.text)
              if (!d) return <p className="hint">{t('These versions are too long to compare here.')}</p>
              if (!d.some((l) => l.op !== ' ')) return <p className="hint">{t('The two versions are the same.')}</p>
              return <DiffLines lines={d} />
            })()
          ) : (
            <Html html={shown.html} open={open} className="wiki-page" />
          )}
          {!archived && (
            <div className="entry-actions">
              <button className="quiet" onClick={() => setShown(null)}>
                {t('Close')}
              </button>
              <button onClick={() => onRestore(shown.text)}>{t('Bring this version back')}</button>
            </div>
          )}
        </section>
      )}
      {h.history.length > 0 && (
        <section aria-label={t('Who did what')}>
          <h4>{t('Who did what')}</h4>
          <ul className="wiki-log">
            {h.history.map((l, i) => (
              <li key={i}>
                <time dateTime={l.at} title={full(l.at)}>
                  {dated(l.at)}
                </time>{' '}
                <strong>{l.by}</strong> {said(l.what)}
              </li>
            ))}
          </ul>
        </section>
      )}
    </div>
  )
}

function Retitle({ channel, page, onDone }: { channel: string; page: WikiPage; onDone: (p: WikiPage) => void }) {
  const [to, setTo] = useState(page.name)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const submit = async (e: FormEvent) => {
    e.preventDefault()
    const n = to.trim()
    const bad = nameProblem(n)
    if (bad) return setError(bad)
    if (n === page.name) return
    setBusy(true)
    setError(null)
    try {
      onDone(await api.retitlePage(channel, page.name, n, page.revision))
    } catch (err) {
      setError((err as ApiError).message)
    } finally {
      setBusy(false)
    }
  }
  return (
    <form className="channel-form" onSubmit={submit}>
      <label>
        <span className="label-line">{t('New name')}</span>
        <input value={to} onChange={(e) => setTo(e.target.value)} autoFocus />
      </label>
      <p className="hint">
        {t('Every link to the page follows it, in other pages and in posts. Its history goes with it.')}
      </p>
      {error && <p role="alert" className="error">{error}</p>}
      <div className="entry-actions">
        <button type="submit" disabled={busy || !to.trim() || to.trim() === page.name}>
          {t('Retitle')}
        </button>
      </div>
    </form>
  )
}

function DeletePage({ channel, page, onDone }: { channel: string; page: WikiPage; onDone: () => void }) {
  const [history, setHistory] = useState<'keep' | 'erase'>('keep')
  const [links, setLinks] = useState<string[] | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  useEffect(() => {
    api
      .pageLinks(channel, page.name)
      .then((r) => setLinks(r.linked_from))
      .catch((e: ApiError) => setError(e.message))
  }, [channel, page.name])

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    setBusy(true)
    setError(null)
    try {
      await api.deletePage(channel, page.name, page.revision, history)
      onDone()
    } catch (err) {
      setError((err as ApiError).message)
    } finally {
      setBusy(false)
    }
  }
  const label = (p: string) => wikiPageOf(p)?.page ?? p
  return (
    <form className="channel-form delete-post" onSubmit={submit}>
      {links === null ? (
        <div aria-busy="true" />
      ) : links.length === 0 ? (
        <p className="hint">{t('Nothing links to this page.')}</p>
      ) : (
        <>
          <p>{plural(links.length, '{n} note links to this page; its link will point nowhere:', '{n} notes link to this page; their links will point nowhere:')}</p>
          <ul className="wiki-list">
            {links.map((p) => (
              <li key={p} title={p}>
                {label(p)}
              </li>
            ))}
          </ul>
        </>
      )}
      <fieldset>
        <legend>{t('What it said')}</legend>
        <label className="choice">
          <input type="radio" name="history" value="keep" checked={history === 'keep'} onChange={() => setHistory('keep')} />
          <span>
            <strong>{t('Keep its history')}</strong>
            <span className="hint">
              {t('Its versions stay, the last one included: anyone can read them, and a page made again with this name continues them.')}
            </span>
          </span>
        </label>
        <label className="choice">
          <input type="radio" name="history" value="erase" checked={history === 'erase'} onChange={() => setHistory('erase')} />
          <span>
            <strong>{t('Delete it for good')}</strong>
            <span className="hint">
              {t('The page and every earlier version are deleted for good: not to the vault’s trash, and nothing can bring them back. For sensitive information. Copies in backups are removed by an administrator.')}
            </span>
          </span>
        </label>
      </fieldset>
      {error && <p role="alert" className="error">{error}</p>}
      <div className="entry-actions">
        <button type="submit" className="danger" disabled={busy}>
          {history === 'erase' ? t('Delete the page for good') : t('Delete the page')}
        </button>
      </div>
    </form>
  )
}
