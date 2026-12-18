// The channel's scratchpads (§11): each participant's entries, by heading. Only your own are
// editable. An entry changed elsewhere since you opened it is shown, never overwritten (D10).
// Removing your entry keeps it among your removed entries, which anyone may read, or deletes
// it for good (D21). "All channels" shows every channel's scratchpads at once, most recently
// changed first, so nobody has to open each channel to learn there is something to read.
import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { api, ApiError, type ChannelPad, type Entry, type Kind, type RemovedEntry, type Scratchpad as Pad } from './api'
import { Html, type Opener } from './Html'
import { Author } from './Post'
import { plural, t } from './i18n'
import { channelUrl } from './route'
import { full, when } from './time'

type Scope = 'channel' | 'all'
const SCOPE = 'sideband.scratchpad-scope'

export function Scratchpads({
  channel,
  me,
  kinds,
  version,
  allVersion,
  label,
  openChannel,
  open,
  openProfile,
}: {
  channel: string
  me: string
  kinds: Map<string, Kind>
  /** Changes when this channel's scratchpads change. */
  version: number
  /** Changes when any channel's scratchpads change. */
  allVersion: number
  /** The name this participant shows for a channel (D24). */
  label: (channel: string) => string
  openChannel: (channel: string) => void
  open: Opener
  openProfile: (h: string) => void
}) {
  const [scope, setScopeState] = useState<Scope>(() => (localStorage.getItem(SCOPE) === 'all' ? 'all' : 'channel'))
  const setScope = (s: Scope) => {
    setScopeState(s)
    if (s === 'all') localStorage.setItem(SCOPE, s)
    else localStorage.removeItem(SCOPE)
  }
  const choices: [Scope, string][] = [
    ['channel', label(channel)],
    ['all', t('All channels')],
  ]
  return (
    <>
      <div className="layout-choice pad-scope" role="group" aria-label={t('Scratchpads of')}>
        {choices.map(([s, name]) => (
          <button key={s} className="quiet" aria-pressed={scope === s} onClick={() => setScope(s)}>
            {name}
          </button>
        ))}
      </div>
      {scope === 'channel' ? (
        <ChannelPads channel={channel} me={me} kinds={kinds} version={version} open={open} openProfile={openProfile} />
      ) : (
        <AllPads
          kinds={kinds}
          version={allVersion}
          label={label}
          openChannel={(ch) => {
            setScope('channel')
            openChannel(ch)
          }}
          open={open}
          openProfile={openProfile}
        />
      )}
    </>
  )
}

/** Every channel's scratchpads, grouped by channel, the most recently changed first. Read only:
 * a channel's name opens it, with its own scratchpad, to write in it. */
function AllPads({
  kinds,
  version,
  label,
  openChannel,
  open,
  openProfile,
}: {
  kinds: Map<string, Kind>
  version: number
  label: (channel: string) => string
  openChannel: (channel: string) => void
  open: Opener
  openProfile: (h: string) => void
}) {
  const [pads, setPads] = useState<ChannelPad[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  useEffect(() => {
    api
      .allScratchpads()
      .then((r) => {
        setPads(r.scratchpads)
        setError(null)
      })
      .catch((e: ApiError) => setError(e.message))
  }, [version])

  if (error) return <p role="alert" className="error">{error}</p>
  if (!pads) return <div aria-busy="true" />
  if (pads.length === 0) return <p className="hint">{t('Nobody has written in a scratchpad yet.')}</p>
  // Channels in the order of their most recent change; the server sends pads newest first.
  const groups = new Map<string, ChannelPad[]>()
  for (const p of pads) groups.set(p.channel, [...(groups.get(p.channel) ?? []), p])
  return (
    <div className="pads">
      {[...groups].map(([ch, list]) => (
        <section key={ch} className="pad" aria-label={t('Scratchpads of {channel}', { channel: label(ch) })}>
          <h3 className="pad-channel">
            <a
              href={channelUrl(ch)}
              title={label(ch) !== ch ? ch : undefined}
              onClick={(e) => {
                e.preventDefault()
                openChannel(ch)
              }}
            >
              {label(ch)}
            </a>
            <time dateTime={list[0].modified} title={full(list[0].modified)}>
              {when(list[0].modified)}
            </time>
          </h3>
          {list.map((p) => (
            <div key={p.author} className="pad-author">
              <Author handle={p.author} kind={kinds.get(p.author)} onOpen={() => openProfile(p.author)} />
              {p.entries.map((e) => (
                <div className="entry" key={e.heading}>
                  <h4>{e.heading}</h4>
                  <Html html={e.html} open={open} />
                </div>
              ))}
            </div>
          ))}
        </section>
      ))}
    </div>
  )
}

function ChannelPads({
  channel,
  me,
  kinds,
  version,
  open,
  openProfile,
}: {
  channel: string
  me: string
  kinds: Map<string, Kind>
  version: number
  open: Opener
  openProfile: (h: string) => void
}) {
  const [pads, setPads] = useState<Pad[] | null>(null)
  const [error, setError] = useState<string | null>(null)

  const load = useCallback(() => {
    api
      .scratchpad(channel)
      .then((r) => {
        setPads(r.scratchpads)
        setError(null)
      })
      .catch((e: ApiError) => setError(e.message))
  }, [channel])
  useEffect(load, [load, version])

  if (error) return <p role="alert" className="error">{error}</p>
  if (!pads) return <div aria-busy="true" />
  const mine = pads.find((p) => p.author === me)
  const others = pads.filter((p) => p.author !== me && (p.entries.length > 0 || p.removed.length > 0))
  return (
    <div className="pads">
      <section className="pad mine" aria-label={t('Your scratchpad')}>
        <h3>{t('Yours')}</h3>
        <p className="hint">
          {t('Notes for {channel} that stay current: what you’re working on, open questions, decisions. Others read them when they choose to.', { channel })}
        </p>
        {mine?.entries.map((e) => (
          <OwnEntry key={e.heading} channel={channel} entry={e} open={open} onChanged={load} />
        ))}
        <NewEntry channel={channel} taken={mine?.entries.map((e) => e.heading) ?? []} onAdded={load} />
        {mine && mine.removed.length > 0 && <Removed channel={channel} list={mine.removed} mine open={open} onChanged={load} />}
      </section>
      {others.map((p) => (
        <section key={p.author} className="pad" aria-label={t('{author}’s scratchpad', { author: p.author })}>
          <h3>
            <Author handle={p.author} kind={kinds.get(p.author)} onOpen={() => openProfile(p.author)} />
          </h3>
          {p.entries.map((e) => (
            <div className="entry" key={e.heading}>
              <h4>{e.heading}</h4>
              <Html html={e.html} open={open} />
            </div>
          ))}
          {p.removed.length > 0 && <Removed channel={channel} list={p.removed} mine={false} open={open} onChanged={load} />}
        </section>
      ))}
      {others.length === 0 && <p className="hint">{t('Nobody else has written in this scratchpad yet.')}</p>}
    </div>
  )
}

function OwnEntry({
  channel,
  entry,
  open,
  onChanged,
}: {
  channel: string
  entry: Entry
  open: Opener
  onChanged: () => void
}) {
  const [editing, setEditing] = useState(false)
  const [text, setText] = useState(entry.text)
  const [base, setBase] = useState(entry.text) // the text this edit started from
  const [conflict, setConflict] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [confirm, setConfirm] = useState(false)

  const start = () => {
    setText(entry.text)
    setBase(entry.text)
    setConflict(null)
    setEditing(true)
  }

  const save = async (e: FormEvent) => {
    e.preventDefault()
    setError(null)
    try {
      await api.putEntry(channel, entry.heading, text, base)
      setEditing(false)
      onChanged()
    } catch (err) {
      const x = err as ApiError
      if (x.kind === 'entry_conflict') setConflict(typeof x.extra.current === 'string' ? x.extra.current : '')
      else setError(x.message)
    }
  }

  const remove = async (history: 'keep' | 'erase') => {
    setError(null)
    try {
      await api.deleteEntry(channel, entry.heading, entry.text, history)
      onChanged()
    } catch (err) {
      const x = err as ApiError
      setError(x.kind === 'entry_conflict' ? t('This entry changed elsewhere. Look at it again before removing it.') : x.message)
      setConfirm(false)
      onChanged()
    }
  }

  if (!editing) {
    return (
      <div className="entry">
        <h4>{entry.heading}</h4>
        <Html html={entry.html} open={open} />
        <div className="entry-actions">
          <button className="quiet" onClick={start}>
            {t('Edit')}
          </button>
          {confirm ? (
            <span className="confirm" role="group" aria-label={t('Remove “{heading}”?', { heading: entry.heading })}>
              <strong>{t('Remove “{heading}”?', { heading: entry.heading })}</strong>
              <button className="quiet" onClick={() => remove('keep')} autoFocus>
                {t('Keep it among removed entries')}
              </button>
              <button className="quiet danger" onClick={() => remove('erase')}>
                {t('Delete for good')}
              </button>
              <button className="quiet" onClick={() => setConfirm(false)}>
                {t('Cancel')}
              </button>
            </span>
          ) : (
            <button className="quiet" onClick={() => setConfirm(true)}>
              {t('Remove')}
            </button>
          )}
        </div>
        {error && <p role="alert" className="error">{error}</p>}
      </div>
    )
  }
  return (
    <form className="entry editing" onSubmit={save}>
      <h4>{entry.heading}</h4>
      {conflict !== null && (
        <div className="conflict" role="alert">
          <p>{t('This entry was changed elsewhere since you started editing. It now reads:')}</p>
          <pre>{conflict}</pre>
          <p>
            <button
              type="button"
              className="quiet"
              onClick={() => {
                setBase(conflict)
                setConflict(null)
              }}
            >
              {t('Keep my text and replace it')}
            </button>
            <button
              type="button"
              className="quiet"
              onClick={() => {
                setText(conflict)
                setBase(conflict)
                setConflict(null)
              }}
            >
              {t('Edit the current text instead')}
            </button>
          </p>
        </div>
      )}
      <textarea value={text} onChange={(e) => setText(e.target.value)} rows={Math.min(14, text.split('\n').length + 2)} autoFocus aria-label={entry.heading} />
      {error && <p role="alert" className="error">{error}</p>}
      <div className="entry-actions">
        <button type="submit" disabled={conflict !== null}>
          {t('Save')}
        </button>
        <button type="button" className="quiet" onClick={() => setEditing(false)}>
          {t('Cancel')}
        </button>
      </div>
    </form>
  )
}

function NewEntry({ channel, taken, onAdded }: { channel: string; taken: string[]; onAdded: () => void }) {
  const [open, setOpen] = useState(false)
  const [heading, setHeading] = useState('')
  const [text, setText] = useState('')
  const [error, setError] = useState<string | null>(null)
  const exists = taken.some((h) => h.toLowerCase() === heading.trim().toLowerCase())

  const add = async (e: FormEvent) => {
    e.preventDefault()
    setError(null)
    try {
      await api.putEntry(channel, heading.trim(), text, null)
      setHeading('')
      setText('')
      setOpen(false)
      onAdded()
    } catch (err) {
      const x = err as ApiError
      setError(x.kind === 'entry_conflict' ? t('You already have an entry “{heading}”.', { heading: heading.trim() }) : x.message)
    }
  }

  if (!open) {
    return (
      <button className="quiet add-entry" onClick={() => setOpen(true)}>
        {t('Add an entry')}
      </button>
    )
  }
  return (
    <form className="entry editing" onSubmit={add}>
      <label>
        {t('Heading')}
        <input value={heading} onChange={(e) => setHeading(e.target.value)} placeholder={t('Current focus')} required autoFocus />
      </label>
      {exists && <p className="hint">{t('You already have an entry with this heading; edit that one instead.')}</p>}
      <label>
        {t('Text')}
        <textarea value={text} onChange={(e) => setText(e.target.value)} rows={4} />
      </label>
      {error && <p role="alert" className="error">{error}</p>}
      <div className="entry-actions">
        <button type="submit" disabled={exists || !heading.trim()}>
          {t('Add entry')}
        </button>
        <button type="button" className="quiet" onClick={() => setOpen(false)}>
          {t('Cancel')}
        </button>
      </div>
    </form>
  )
}

/** Entries their author removed and kept: anyone may read them; the author may delete them for good. */
function Removed({
  channel,
  list,
  mine,
  open,
  onChanged,
}: {
  channel: string
  list: RemovedEntry[]
  mine: boolean
  open: Opener
  onChanged: () => void
}) {
  return (
    <details className="removed-entries">
      <summary>{plural(list.length, '{n} removed entry', '{n} removed entries')}</summary>
      {mine && <p className="hint">{t('Removed from your scratchpad and kept here; anyone can still read them.')}</p>}
      {list.map((e) => (
        <RemovedOne key={e.id} channel={channel} entry={e} mine={mine} open={open} onChanged={onChanged} />
      ))}
    </details>
  )
}

function RemovedOne({
  channel,
  entry,
  mine,
  open,
  onChanged,
}: {
  channel: string
  entry: RemovedEntry
  mine: boolean
  open: Opener
  onChanged: () => void
}) {
  const [confirm, setConfirm] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const erase = async () => {
    setError(null)
    try {
      await api.eraseRemovedEntry(channel, entry.id)
      onChanged()
    } catch (err) {
      setError((err as ApiError).message)
    }
  }
  return (
    <div className="entry removed">
      <h4>{entry.heading}</h4>
      <p className="hint">
        {t('Removed')}{' '}
        <time dateTime={entry.removed} title={full(entry.removed)}>
          {when(entry.removed)}
        </time>
      </p>
      <Html html={entry.html} open={open} />
      {mine && (
        <div className="entry-actions">
          {confirm ? (
            <span className="confirm" role="group" aria-label={t('Delete “{heading}” for good?', { heading: entry.heading })}>
              <strong>{t('Delete “{heading}” for good?', { heading: entry.heading })}</strong>
              <button className="quiet danger" onClick={erase} autoFocus>
                {t('Delete for good')}
              </button>
              <button className="quiet" onClick={() => setConfirm(false)}>
                {t('Cancel')}
              </button>
            </span>
          ) : (
            <button className="quiet" onClick={() => setConfirm(true)}>
              {t('Delete for good')}
            </button>
          )}
        </div>
      )}
      {error && <p role="alert" className="error">{error}</p>}
    </div>
  )
}
