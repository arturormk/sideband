// Editing one of your posts (D17), over the whole work area: its text, summary, rationale and
// tags. Attachments stay as published. The vault keeps every earlier version.
import { useEffect, useRef, useState, type KeyboardEvent } from 'react'
import { api, ApiError, type Kind, type Post } from './api'
import { DetailFields, mentionsIn, SplitEditor, tagsIn, type DetailValues } from './Editor'
import type { Opener } from './Html'
import { IconButton } from './Icons'
import { t } from './i18n'
import { entry, isMobile, pushOver } from './mobile'

export function PostEditor({
  post,
  kinds,
  open,
  onSaved,
  onClose,
}: {
  post: Post
  kinds: Map<string, Kind>
  open: Opener
  onSaved: (p: Post) => void
  onClose: () => void
}) {
  const initial = {
    body: post.body ?? '',
    summary: post.summary ?? '',
    rationale: post.rationale ?? '',
    tags: post.tags.join(' '),
  }
  const [v, setV] = useState(initial)
  const [base, setBase] = useState(post.revision ?? '')
  const [error, setError] = useState<string | null>(null)
  const [conflict, setConflict] = useState<Post | null>(null)
  const [busy, setBusy] = useState(false)
  const text = useRef<HTMLTextAreaElement>(null)

  useEffect(() => {
    const el = text.current
    if (el) {
      el.focus()
      el.setSelectionRange(el.value.length, el.value.length)
    }
  }, [])

  const dirty =
    v.body !== initial.body ||
    v.summary !== initial.summary ||
    v.rationale !== initial.rationale ||
    tagsIn(v.tags).join(' ') !== tagsIn(initial.tags).join(' ')
  const empty = !v.body.trim() && !v.summary.trim() && post.attachments.length === 0

  // On a phone, Back leaves the editor, asking first as Cancel does. (The entry it leaves was
  // pushed when the editor opened.)
  const ended = useRef(false)
  useEffect(() => {
    const f = () => {
      if (!isMobile() || ended.current || entry().over === 'edit') return
      if (!dirty || confirm(t('Discard your changes to this post?'))) onClose()
      else pushOver('edit')
    }
    window.addEventListener('popstate', f)
    return () => window.removeEventListener('popstate', f)
  }, [dirty, onClose])

  const save = async () => {
    if (busy || empty) return
    setBusy(true)
    setError(null)
    try {
      const p = await api.editPost(post.id, {
        revision: base,
        body: v.body,
        summary: v.summary.trim() || null,
        rationale: v.rationale.trim() || null,
        tags: tagsIn(v.tags),
        mentions: mentionsIn(v.body, kinds),
      })
      ended.current = true
      onSaved(p)
    } catch (e) {
      const x = e as ApiError
      if (x.kind === 'changed' && x.extra.current) {
        setConflict(x.extra.current as Post)
        setError(t('This post changed since you opened it (in another tab, or it was moved). Nothing was saved.'))
      } else if (x.kind === 'rate_limited') {
        setError(t('You’re posting faster than the channel allows. Wait a minute and publish again.'))
      } else {
        setError(x.message)
      }
    } finally {
      setBusy(false)
    }
  }

  const cancel = () => {
    if (!dirty || confirm(t('Discard your changes to this post?'))) {
      ended.current = true
      onClose()
    }
  }

  const keys = (e: KeyboardEvent) => {
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
      e.preventDefault()
      save()
    } else if (e.key === 'Escape') {
      e.preventDefault()
      cancel()
    }
  }

  return (
    <section className="composer full editing" aria-label={t('Edit post {seq} in {channel}', { seq: post.seq, channel: post.channel })}>
      <header className="editor-head">
        <h2>{t('Editing post {seq} in {channel}', { seq: post.seq, channel: post.channel })}</h2>
        <p className="hint">{t('The earlier text is kept: anyone can see it.')}</p>
        <span className="spacer" />
        <IconButton icon="close" label={t('Cancel')} onClick={cancel} />
      </header>
      <DetailFields v={v} set={(k: keyof DetailValues, x: string) => setV((o) => ({ ...o, [k]: x }))} onKeyDown={keys} />
      <SplitEditor
        textRef={text}
        value={v.body}
        onChange={(body) => setV((o) => ({ ...o, body }))}
        channel={post.channel}
        open={open}
        label={t('Post')}
        onKeyDown={keys}
      />
      {post.attachments.length > 0 && (
        <p className="hint">
          {t('Attachments stay as they were published: {list}', { list: post.attachments.map((a) => a.name).join(', ') })}
        </p>
      )}
      {error && (
        <div role="alert" className="error">
          <p>{error}</p>
          {conflict && (
            <button
              className="quiet"
              onClick={() => {
                setBase(conflict.revision ?? '')
                setConflict(null)
                setError(t('Save again to replace the current text with yours; it is kept as an earlier version.'))
              }}
            >
              {t('Keep my text')}
            </button>
          )}
        </div>
      )}
      <div className="bar">
        <span className="spacer" />
        <button className="quiet" onClick={cancel}>
          {t('Cancel')}
        </button>
        <button className="publish" onClick={save} disabled={busy || empty || !dirty} title="Ctrl+Enter">
          {busy ? t('Saving…') : t('Save')}
        </button>
      </div>
    </section>
  )
}
