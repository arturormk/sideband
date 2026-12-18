// The channel's scratchpads (§11): each participant's entries, by heading. Only your own are
// editable. An entry changed elsewhere since you opened it is shown, never overwritten (D10).
import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { api, ApiError, type Entry, type Kind, type Scratchpad as Pad } from './api'
import { Html, type Opener } from './Html'
import { Author } from './Post'
import { t } from './i18n'

export function Scratchpads({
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
  const others = pads.filter((p) => p.author !== me && p.entries.length > 0)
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

  const remove = async () => {
    setError(null)
    try {
      await api.deleteEntry(channel, entry.heading, entry.text)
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
            <>
              <button className="quiet danger" onClick={remove}>
                {t('Remove “{heading}”', { heading: entry.heading })}
              </button>
              <button className="quiet" onClick={() => setConfirm(false)}>
                {t('Keep it')}
              </button>
            </>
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
