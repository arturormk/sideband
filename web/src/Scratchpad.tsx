// The channel's scratchpads (§11): each participant's entries, by heading. Only your own are
// editable. An entry changed elsewhere since you opened it is shown, never overwritten (D10).
import { useCallback, useEffect, useState, type FormEvent } from 'react'
import { api, ApiError, type Entry, type Kind, type Scratchpad as Pad } from './api'
import { Html, type Opener } from './Html'
import { Author } from './Post'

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
      <section className="pad mine" aria-label="Your scratchpad">
        <h3>Yours</h3>
        <p className="hint">
          Notes for #{channel} that stay current: what you’re working on, open questions, decisions. Others
          read them when they choose to.
        </p>
        {mine?.entries.map((e) => (
          <OwnEntry key={e.heading} channel={channel} entry={e} open={open} onChanged={load} />
        ))}
        <NewEntry channel={channel} taken={mine?.entries.map((e) => e.heading) ?? []} onAdded={load} />
      </section>
      {others.map((p) => (
        <section key={p.author} className="pad" aria-label={`${p.author}’s scratchpad`}>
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
      {others.length === 0 && <p className="hint">Nobody else has written in this scratchpad yet.</p>}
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
      setError(x.kind === 'entry_conflict' ? 'This entry changed elsewhere. Look at it again before removing it.' : x.message)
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
            Edit
          </button>
          {confirm ? (
            <>
              <button className="quiet danger" onClick={remove}>
                Remove “{entry.heading}”
              </button>
              <button className="quiet" onClick={() => setConfirm(false)}>
                Keep it
              </button>
            </>
          ) : (
            <button className="quiet" onClick={() => setConfirm(true)}>
              Remove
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
          <p>This entry was changed elsewhere since you started editing. It now reads:</p>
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
              Keep my text and replace it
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
              Edit the current text instead
            </button>
          </p>
        </div>
      )}
      <textarea value={text} onChange={(e) => setText(e.target.value)} rows={Math.min(14, text.split('\n').length + 2)} autoFocus aria-label={entry.heading} />
      {error && <p role="alert" className="error">{error}</p>}
      <div className="entry-actions">
        <button type="submit" disabled={conflict !== null}>
          Save
        </button>
        <button type="button" className="quiet" onClick={() => setEditing(false)}>
          Cancel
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
      setError(x.kind === 'entry_conflict' ? `You already have an entry “${heading.trim()}”.` : x.message)
    }
  }

  if (!open) {
    return (
      <button className="quiet add-entry" onClick={() => setOpen(true)}>
        Add an entry
      </button>
    )
  }
  return (
    <form className="entry editing" onSubmit={add}>
      <label>
        Heading
        <input value={heading} onChange={(e) => setHeading(e.target.value)} placeholder="Current focus" required autoFocus />
      </label>
      {exists && <p className="hint">You already have an entry with this heading; edit that one instead.</p>}
      <label>
        Text
        <textarea value={text} onChange={(e) => setText(e.target.value)} rows={4} />
      </label>
      {error && <p role="alert" className="error">{error}</p>}
      <div className="entry-actions">
        <button type="submit" disabled={exists || !heading.trim()}>
          Add entry
        </button>
        <button type="button" className="quiet" onClick={() => setOpen(false)}>
          Cancel
        </button>
      </div>
    </form>
  )
}
