// Choosing one of the channel's documents (D22) to put in a wiki page: as a link, or, for an
// image, shown in the text. Nothing is uploaded here: documents arrive with posts.
import { useEffect, useRef, useState } from 'react'
import { api, ApiError, type Doc, type DocList } from './api'
import { Snippet } from './Documents'
import { t } from './i18n'
import { full, when } from './time'

export type InsertAs = 'link' | 'image'

/** What the server shows as an image in a text (`render.rs`, `kind`). */
const shownInText = (d: Doc) => /\.(png|jpe?g|gif|webp|svg)$/i.test(d.current.name)
const thumb = (d: Doc) => (/\.svg$/i.test(d.current.name) ? d.current.url : `${d.current.url}?size=512`)

/** The Markdown for a document's current version, by its full path, as posts link theirs.
 * In a table's row the `|` is escaped, or it would end the cell. */
export function markdownFor(d: Doc, as: InsertAs, text: string, inTable: boolean): string {
  return `${as === 'image' ? '!' : ''}[[${d.current.path}${inTable ? '\\|' : '|'}${text || d.current.name}]]`
}

/** Put `d` in the page at the caret, or at the end if the caret was never placed. A link takes
 * the selected text as its own. Typed in as the browser does, so that Ctrl+Z takes it out. */
export function insertDocument(area: HTMLTextAreaElement, d: Doc, as: InsertAs, placed: boolean) {
  const { value } = area
  area.focus()
  if (!placed) area.setSelectionRange(value.length, value.length)
  const { selectionStart: start, selectionEnd: end } = area
  const selected = value.slice(start, end)
  const asText = as === 'link' && selected.trim() !== '' && !/[[\]|\n]/.test(selected)
  // A selection that can't be the link's text stays: the document goes after it.
  if (!asText) area.setSelectionRange(end, end)
  const line = value.slice(value.lastIndexOf('\n', end - 1) + 1, end)
  const gap = placed || value === '' || value.endsWith('\n\n') ? '' : value.endsWith('\n') ? '\n' : '\n\n'
  const md = gap + markdownFor(d, as, asText ? selected : '', !gap && /^\s*\|/.test(line))
  document.execCommand('insertText', false, md)
}

export function InsertDocument({
  channel,
  onPick,
  onClose,
}: {
  channel: string
  onPick: (d: Doc, as: InsertAs) => void
  onClose: () => void
}) {
  const [q, setQ] = useState('')
  const [query, setQuery] = useState('') // q, once typing pauses
  const [list, setList] = useState<DocList | null>(null)
  const [error, setError] = useState<string | null>(null)
  const box = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    const d = box.current
    if (d && !d.open) d.showModal()
  }, [])
  useEffect(() => {
    const h = setTimeout(() => setQuery(q.trim()), 300)
    return () => clearTimeout(h)
  }, [q])
  useEffect(() => {
    let gone = false
    api
      .documents({ channel, q: query || undefined })
      .then((r) => {
        if (gone) return
        setList(r)
        setError(null)
      })
      .catch((e: ApiError) => !gone && setError(e.message))
    return () => {
      gone = true
    }
  }, [channel, query])

  const pick = (d: Doc, as: InsertAs) => {
    // Closed first: the page's text can't take the focus while the dialog is open.
    box.current?.close()
    onPick(d, as)
  }
  const docs = list?.documents.filter((d) => !d.current.removed && d.current.url) ?? []
  return (
    <dialog ref={box} className="insert-document" aria-labelledby="insert-title" onClose={onClose}>
      <header>
        <h2 id="insert-title">{t('Insert a document')}</h2>
        <button type="button" className="quiet" onClick={() => box.current?.close()}>
          {t('Cancel')}
        </button>
      </header>
      <input
        type="search"
        autoFocus
        value={q}
        onChange={(e) => setQ(e.target.value)}
        placeholder={t('Search the documents of {channel}', { channel })}
        aria-label={t('Search documents')}
      />
      {error && <p role="alert" className="error">{error}</p>}
      {list && docs.length === 0 && (
        <p className="hint">
          {query ? t('No document matches.') : t('No documents here yet. Attach a file to a post, and it can be inserted.')}
        </p>
      )}
      <ul>
        {docs.map((d) => (
          <li key={d.id}>
            {shownInText(d) ? <img src={thumb(d)} alt="" loading="lazy" /> : <span className="no-thumb" />}
            <div className="what">
              <span className={`file ${d.kind === 'markdown' ? 'md' : d.kind}`}>{d.name}</span>
              {d.updated && (
                <span className="hint">
                  {d.updated_by && `${d.updated_by}, `}
                  <time dateTime={d.updated} title={full(d.updated)}>
                    {when(d.updated)}
                  </time>
                </span>
              )}
              {d.match?.snippet ? <Snippet text={d.match.snippet} /> : d.summary && <p className="summary">{d.summary}</p>}
            </div>
            <div className="as">
              <button type="button" onClick={() => pick(d, 'link')} aria-label={t('Insert a link to {name}', { name: d.name })}>
                {t('Link')}
              </button>
              {shownInText(d) && (
                <button type="button" onClick={() => pick(d, 'image')} aria-label={t('Show {name} in the page', { name: d.name })}>
                  {t('Image')}
                </button>
              )}
            </div>
          </li>
        ))}
      </ul>
    </dialog>
  )
}
