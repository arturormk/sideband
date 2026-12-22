// Pasted text as a Markdown attachment (an email copied as Markdown, a chat, notes), without
// making a file first. Its name and text can be changed until the post is published: what is
// copied often holds more than everyone here should read.
import { useEffect, useRef, useState, type KeyboardEvent, type SyntheticEvent } from 'react'
import { t } from './i18n'

export interface Doc {
  name: string
  content: string
}

/** The server cuts a file name at 100 bytes (`names::file_name`); this leaves room for `-2.md`. */
const STEM_BYTES = 90

/** `raw` as the server would name the file, without `.md`: '' if nothing usable is left. */
function stem(raw: string): string {
  let s = raw
    .trim()
    .replace(/\.md$/i, '')
    .normalize('NFC')
    .replace(/[^\p{L}\p{N}._-]+/gu, '-')
    .replace(/-{2,}/g, '-')
    .replace(/\.{2,}/g, '.')
  const bytes = new TextEncoder()
  while (bytes.encode(s).length > STEM_BYTES) s = [...s].slice(0, -1).join('')
  return s.replace(/^[.-]+|[.-]+$/g, '')
}

/** A name for pasted text: an email's title or subject, else the first heading, else the time. */
export function suggestName(text: string, now = new Date()): string {
  const title = text
    .split(/\r?\n/)
    .slice(0, 20)
    .map((l) => /^\s*(?:[-*+]\s+)?(?:\*\*|__)?(?:title|subject|asunto)(?:\*\*|__)?\s*:(?:\*\*|__)?\s*(.+)$/i.exec(l)?.[1])
    .find(Boolean)
  const heading = /^#{1,6}[ \t]+(.+)$/m.exec(text)?.[1]
  const two = (n: number) => String(n).padStart(2, '0')
  const time = `${now.getFullYear()}-${two(now.getMonth() + 1)}-${two(now.getDate())}-${two(now.getHours())}${two(now.getMinutes())}`
  return `${stem(title ?? '') || stem(heading ?? '') || `${t('pasted')}-${time}`}.md`
}

/** `name` made safe, and numbered if the post has an attachment called that already. */
export function freeName(name: string, taken: string[]): string {
  const base = stem(name)
  const used = new Set(taken.map((n) => n.toLowerCase()))
  let out = `${base}.md`
  for (let n = 2; used.has(out.toLowerCase()); n++) out = `${base}-${n}.md`
  return out
}

/** The attachment being pasted (`name` null: suggest one as the text comes) or changed. */
export function PasteDocument({
  initial,
  taken,
  onSave,
  onClose,
}: {
  initial: { name: string | null; content: string }
  /** The names of the post's other attachments. */
  taken: string[]
  onSave: (d: Doc) => void
  onClose: () => void
}) {
  const [content, setContent] = useState(initial.content)
  const [typed, setTyped] = useState(initial.name)
  const box = useRef<HTMLDialogElement>(null)
  const area = useRef<HTMLTextAreaElement>(null)
  useEffect(() => {
    const d = box.current
    if (d && !d.open) d.showModal()
    // From its beginning: the caret would otherwise show the end of a long text.
    area.current?.focus()
    area.current?.setSelectionRange(0, 0)
    area.current?.scrollTo(0, 0)
  }, [])

  const name = typed ?? (content.trim() ? freeName(suggestName(content), taken) : '')
  const ready = !!content.trim() && !!stem(name)
  const dirty = content !== initial.content || typed !== initial.name

  const save = () => {
    if (ready) onSave({ name: freeName(name, taken), content })
  }
  const cancel = (e?: SyntheticEvent) => {
    e?.preventDefault()
    if (!dirty || confirm(t('Discard your changes to this text?'))) onClose()
  }
  const keys = (e: KeyboardEvent) => {
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
      e.preventDefault()
      save()
    }
  }

  return (
    <dialog ref={box} className="paste-document" aria-labelledby="paste-title" onCancel={cancel} onClose={onClose}>
      <form
        onSubmit={(e) => {
          e.preventDefault()
          save()
        }}
      >
        <h2 id="paste-title">{initial.name === null ? t('Paste as an attachment') : t('Edit the attachment')}</h2>
        <label>
          {t('File name')}
          <input value={name} onChange={(e) => setTyped(e.target.value)} spellCheck={false} />
        </label>
        <label className="paste-text">
          {t('Text (Markdown)')}
          <textarea
            ref={area}
            value={content}
            placeholder={t('Paste the text here.')}
            onChange={(e) => setContent(e.target.value)}
            onKeyDown={keys}
          />
        </label>
        <p className="hint">
          {t('Everyone here will be able to read it: take out what they shouldn’t see. Images and files in the original don’t come along; attach them separately.')}
        </p>
        <div className="entry-actions">
          <button type="submit" disabled={!ready}>
            {initial.name === null ? t('Attach') : t('Save')}
          </button>
          <button type="button" className="quiet" onClick={() => cancel()}>
            {t('Cancel')}
          </button>
        </div>
      </form>
    </dialog>
  )
}
