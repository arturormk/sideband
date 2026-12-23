// Writing a post: the body, optionally a summary and rationale (§10), tags, a reply, and
// attachments. Small at the foot of the stream, or expanded over the whole work area with the
// Markdown source beside its preview. Files go to a draft through tus (resumable) before publishing; Markdown files
// are sent with the post as documents, which become notes in the vault; so is text pasted as an
// attachment, which never was a file. A post can carry a new
// version of a document (D22): one of its attachments then replaces the document's current
// version.
import { useCallback, useEffect, useRef, useState, type ClipboardEvent, type DragEvent, type KeyboardEvent } from 'react'
import * as tus from 'tus-js-client'
import { api, ApiError, type Doc as Document, type DraftFile, type Kind, type Post } from './api'
import { DetailFields, mentionsIn, SplitEditor, tagsIn } from './Editor'
import { Html, type Opener } from './Html'
import { IconButton } from './Icons'
import { t } from './i18n'
import { useMobile, useOverlay } from './mobile'
import { PasteDocument, type Doc } from './PasteDocument'

interface Saved {
  draft?: string
  body: string
  summary: string
  rationale: string
  tags: string
}

interface Uploading {
  key: string
  name: string
  sent: number
  total: number
  error?: string
  upload: tus.Upload
}

const blank: Saved = { body: '', summary: '', rationale: '', tags: '' }
const store = (ch: string) => `sideband.compose.${ch}`
/** Markdown attachments, apart from the text: too large to keep, they must not cost it. */
const docStore = (ch: string) => `sideband.compose-docs.${ch}`

function loadSaved(ch: string): Saved {
  try {
    return { ...blank, ...JSON.parse(localStorage.getItem(store(ch)) ?? '{}') }
  } catch {
    return blank
  }
}

function loadDocs(ch: string): Doc[] {
  try {
    const list: unknown = JSON.parse(localStorage.getItem(docStore(ch)) ?? '[]')
    return Array.isArray(list) ? list.filter((d) => typeof d?.name === 'string' && typeof d?.content === 'string') : []
  } catch {
    return []
  }
}

export function Composer({
  channel,
  kinds,
  replyTo,
  clearReply,
  open,
  onPublished,
  replacing = null,
  clearReplacing = () => {},
  onReplacingStale = () => {},
}: {
  channel: string
  kinds: Map<string, Kind>
  replyTo: Post | null
  clearReply: () => void
  open: Opener
  onPublished: (seq: number) => void
  /** The document whose new version this post carries (D22). */
  replacing?: Document | null
  clearReplacing?: () => void
  /** Someone published a newer version meanwhile: fetch the document again. */
  onReplacingStale?: () => void
}) {
  const [s, setS] = useState<Saved>(() => loadSaved(channel))
  const [files, setFiles] = useState<DraftFile[]>([])
  const [uploads, setUploads] = useState<Uploading[]>([])
  const [docs, setDocs] = useState<Doc[]>(() => loadDocs(channel))
  /** The browser had no room to keep the Markdown attachments. */
  const [unkept, setUnkept] = useState(false)
  /** The text being pasted as an attachment, or the attachment being changed. */
  const [pasting, setPasting] = useState<{ name: string | null; content: string }>({ name: null, content: '' })
  const { open: pasteOpen, show: showPaste, hide: hidePaste } = useOverlay('paste')
  const [details, setDetails] = useState(() => !!(s.summary || s.rationale || s.tags))
  const [preview, setPreview] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [dragging, setDragging] = useState(false)
  const { open: expanded, show: expand, hide: collapse } = useOverlay('composer')
  // On a phone, one line until it is touched, and again once something else is.
  const mobile = useMobile()
  const [active, setActive] = useState(false)
  const section = useRef<HTMLElement>(null)
  const [replaceWith, setReplaceWith] = useState<string | null>(null)
  const draftId = useRef<Promise<string> | null>(s.draft ? Promise.resolve(s.draft) : null)
  const fileInput = useRef<HTMLInputElement>(null)
  const text = useRef<HTMLTextAreaElement>(null)

  // Files already in the draft this text was written with (the page was reloaded).
  // The Workspace keys the composer by channel, so another channel starts afresh.
  useEffect(() => {
    const saved = loadSaved(channel)
    if (saved.draft) {
      api
        .draft(saved.draft)
        .then((d) => setFiles(d.files))
        .catch(() => {
          // Expired or published elsewhere: start again without it.
          draftId.current = null
          setS((x) => ({ ...x, draft: undefined }))
        })
    }
  }, [channel])

  useEffect(() => {
    const empty = !s.body && !s.summary && !s.rationale && !s.tags && !s.draft
    if (empty) return localStorage.removeItem(store(channel))
    try {
      localStorage.setItem(store(channel), JSON.stringify(s))
    } catch {
      // The browser's storage is full: the text goes before the attachments.
      localStorage.removeItem(docStore(channel))
      setUnkept(true)
      try {
        localStorage.setItem(store(channel), JSON.stringify(s))
      } catch {
        // Not kept either; it is still on the screen.
      }
    }
  }, [s, channel])
  useEffect(() => {
    setUnkept(false)
    if (!docs.length) return localStorage.removeItem(docStore(channel))
    try {
      localStorage.setItem(docStore(channel), JSON.stringify(docs))
    } catch {
      localStorage.removeItem(docStore(channel))
      setUnkept(true)
    }
  }, [docs, channel])

  useEffect(() => {
    if (replyTo) text.current?.focus()
  }, [replyTo])
  useEffect(() => {
    if (expanded) text.current?.focus()
  }, [expanded])
  // A new version says what changed: the summary is offered.
  useEffect(() => {
    if (replacing) setDetails(true)
  }, [replacing])

  const set = (k: keyof Saved) => (v: string) => setS((x) => ({ ...x, [k]: v }))

  const draft = useCallback(() => {
    if (!draftId.current) {
      draftId.current = api.newDraft(channel).then((d) => {
        setS((x) => ({ ...x, draft: d.id }))
        return d.id
      })
      draftId.current.catch(() => (draftId.current = null))
    }
    return draftId.current
  }, [channel])

  const refresh = async (id: string) => {
    try {
      setFiles((await api.draft(id)).files)
    } catch (e) {
      setError((e as ApiError).message)
    }
  }

  const add = async (list: FileList | File[]) => {
    setError(null)
    for (const f of Array.from(list)) {
      if (/\.md$/i.test(f.name)) {
        const content = await f.text()
        setDocs((d) => [...d.filter((x) => x.name !== f.name), { name: f.name, content }])
        continue
      }
      if (!/\.[A-Za-z0-9]{1,10}$/.test(f.name)) {
        setError(t('“{name}” has no file extension. Rename it (for instance to .txt) and attach it again.', { name: f.name }))
        continue
      }
      let id: string
      try {
        id = await draft()
      } catch (e) {
        setError((e as ApiError).message)
        return
      }
      const key = `${f.name}-${f.size}-${f.lastModified}-${Math.random()}`
      const upload = new tus.Upload(f, {
        endpoint: '/uploads',
        chunkSize: 32 * 1024 * 1024,
        retryDelays: [0, 1000, 3000, 5000, 10000],
        metadata: { draft: id, filename: f.name },
        removeFingerprintOnSuccess: true,
        onProgress: (sent, total) =>
          setUploads((u) => u.map((x) => (x.key === key ? { ...x, sent, total } : x))),
        onSuccess: () => {
          setUploads((u) => u.filter((x) => x.key !== key))
          refresh(id)
        },
        onError: (err) => {
          const body = (err as tus.DetailedError).originalResponse?.getBody()
          let msg = t('The upload failed.')
          try {
            msg = JSON.parse(body ?? '').error.message ?? msg
          } catch {
            // not Sideband's JSON
          }
          setUploads((u) => u.map((x) => (x.key === key ? { ...x, error: msg } : x)))
        },
      })
      setUploads((u) => [...u, { key, name: f.name, sent: 0, total: f.size, upload }])
      upload.findPreviousUploads().then((prev) => {
        if (prev.length) upload.resumeFromPreviousUpload(prev[0])
        upload.start()
      })
    }
  }

  // The clipboard's text, if the browser lets us read it; otherwise the box to paste it into.
  const pasteAttachment = async () => {
    let content = ''
    try {
      content = await navigator.clipboard.readText()
    } catch {
      // refused, or not available here
    }
    setPasting({ name: null, content })
    showPaste()
  }
  const saveDoc = (d: Doc) => {
    setDocs((x) => (pasting.name === null ? [...x, d] : x.map((y) => (y.name === pasting.name ? d : y))))
    if (replaceWith !== null && replaceWith === pasting.name) setReplaceWith(d.name)
    hidePaste()
  }

  const cancelUpload = (u: Uploading) => {
    u.upload.abort(true).catch(() => {})
    setUploads((x) => x.filter((y) => y.key !== u.key))
  }

  const removeFile = async (f: DraftFile) => {
    const id = s.draft
    if (!id) return
    try {
      await api.removeFile(id, f.name)
      setFiles((x) => x.filter((y) => y.name !== f.name))
    } catch (e) {
      setError((e as ApiError).message)
    }
  }

  // The attachment that is the new version: the one chosen, else the only one, else the one
  // named like the current version.
  const attached = [...docs.map((d) => d.name), ...files.map((f) => f.name)]
  const newVersion = !replacing
    ? null
    : replaceWith && attached.includes(replaceWith)
      ? replaceWith
      : attached.length === 1
        ? attached[0]
        : (attached.find((n) => n.toLowerCase() === replacing.name.toLowerCase()) ?? attached[0] ?? null)

  const mentions = mentionsIn(s.body, kinds)
  const tags = tagsIn(s.tags)
  const hasContent = !!(s.body.trim() || s.summary.trim() || docs.length || files.length)
  const uploading = uploads.some((u) => !u.error)
  const folded =
    mobile && !active && !expanded && !replyTo && !replacing && !busy && !error && preview === null &&
    attached.length === 0 && uploads.length === 0
  useEffect(() => {
    if (!mobile || !active) return
    const f = (e: PointerEvent) => {
      if (!section.current?.contains(e.target as Node)) setActive(false)
    }
    document.addEventListener('pointerdown', f)
    return () => document.removeEventListener('pointerdown', f)
  }, [mobile, active])

  const reset = () => {
    setS(blank)
    setFiles([])
    setDocs([])
    setUploads([])
    setPreview(null)
    setDetails(false)
    collapse()
    setActive(false)
    draftId.current = null
    setReplaceWith(null)
    clearReply()
    clearReplacing()
  }

  const publish = async () => {
    if (!hasContent || busy || uploading) return
    if (replacing && !newVersion) return setError(t('Attach the new version of {name} first.', { name: replacing.name }))
    setBusy(true)
    setError(null)
    try {
      const r = await api.publish(channel, {
        body: s.body,
        ...(s.summary.trim() ? { summary: s.summary.trim() } : {}),
        ...(s.rationale.trim() ? { rationale: s.rationale.trim() } : {}),
        tags,
        mentions,
        ...(replyTo ? { reply_to: replyTo.id } : {}),
        documents: docs,
        ...(s.draft ? { draft: s.draft } : {}),
        ...(replacing && newVersion ? { replaces: [{ file: newVersion, previous: replacing.current.path }] } : {}),
      })
      reset()
      onPublished(r.seq)
    } catch (e) {
      const x = e as ApiError
      if (x.kind === 'not_current' && replacing) {
        setError(
          t('Someone published a newer version of {name} meanwhile. Look at it in the side pane; publish again to replace it.', {
            name: replacing.name,
          }),
        )
        onReplacingStale()
        return
      }
      setError(x.kind === 'rate_limited' ? t('You’re posting faster than the channel allows. Wait a minute and publish again.') : x.message)
    } finally {
      setBusy(false)
    }
  }

  const discard = async () => {
    if (s.draft) api.discardDraft(s.draft).catch(() => {})
    uploads.forEach((u) => u.upload.abort(true).catch(() => {}))
    reset()
  }

  const togglePreview = async () => {
    if (preview !== null) return setPreview(null)
    try {
      setPreview((await api.render(s.body, channel)).html)
    } catch (e) {
      setError((e as ApiError).message)
    }
  }

  const keys = (e: KeyboardEvent) => {
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) {
      e.preventDefault()
      publish()
    } else if (e.key === 'Escape' && expanded) {
      e.preventDefault()
      collapse()
    }
  }
  const drop = (e: DragEvent) => {
    e.preventDefault()
    setDragging(false)
    if (e.dataTransfer.files.length) add(e.dataTransfer.files)
  }
  const paste = (e: ClipboardEvent) => {
    if (e.clipboardData.files.length) {
      e.preventDefault()
      add(e.clipboardData.files)
    }
  }

  return (
    <section
      ref={section}
      onFocus={() => setActive(true)}
      className={`composer${folded ? ' folded' : ''}${expanded ? ' full' : ''}${dragging ? ' dragging' : ''}`}
      aria-label={t('Write a post in {channel}', { channel })}
      onDragOver={(e) => {
        if (e.dataTransfer.types.includes('Files')) {
          e.preventDefault()
          setDragging(true)
        }
      }}
      onDragLeave={() => setDragging(false)}
      onDrop={drop}
    >
      {expanded && (
        <header className="editor-head">
          <h2>{t('New post in {channel}', { channel })}</h2>
          <span className="spacer" />
          <IconButton icon="collapse" label={t('Back to the small editor')} onClick={() => collapse()} />
        </header>
      )}
      {replyTo && (
        <p className="replying">
          {t('Posting about {seq}, by {author}', { author: replyTo.author, seq: replyTo.seq })}
          <button className="quiet" onClick={clearReply}>
            {t('Remove this link')}
          </button>
        </p>
      )}
      {replacing && (
        <div className="replacing" role="status">
          <p>
            {t('New version of {name}, replacing version {n}.', { name: replacing.name, n: replacing.count })}{' '}
            {attached.length === 0 && t('Attach its file, and say what changed.')}
          </p>
          {attached.length > 1 && (
            <label>
              {t('The new version is')}
              <select value={newVersion ?? ''} onChange={(e) => setReplaceWith(e.target.value)}>
                {attached.map((n) => (
                  <option key={n} value={n}>
                    {n}
                  </option>
                ))}
              </select>
            </label>
          )}
          {attached.length === 0 && <button onClick={() => fileInput.current?.click()}>{t('Choose the file')}</button>}
          <button className="quiet" onClick={() => {
            setReplaceWith(null)
            clearReplacing()
          }}>
            {t('Not a new version')}
          </button>
        </div>
      )}
      {(details || expanded) && !folded && <DetailFields v={s} set={(k, v) => set(k)(v)} onKeyDown={keys} />}
      {expanded ? (
        <SplitEditor
          textRef={text}
          value={s.body}
          onChange={set('body')}
          channel={channel}
          open={open}
          label={t('Post')}
          placeholder={t('Post to {channel}. Markdown works; drop or paste files to attach them.', { channel })}
          onKeyDown={keys}
          onPaste={paste}
        />
      ) : preview !== null ? (
        <div className="preview" aria-label={t('Preview')}>
          {preview ? <Html html={preview} open={open} /> : <p className="hint">{t('Nothing to preview.')}</p>}
        </div>
      ) : (
        <textarea
          ref={text}
          className="body-input"
          rows={folded ? 1 : 3}
          value={s.body}
          placeholder={
            mobile
              ? t('Post to {channel}', { channel })
              : t('Post to {channel}. Markdown works; drop or paste files to attach them.', { channel })
          }
          aria-label={t('Post')}
          onChange={(e) => set('body')(e.target.value)}
          onKeyDown={keys}
          onPaste={paste}
        />
      )}
      {(files.length > 0 || uploads.length > 0 || docs.length > 0) && (
        <ul className="pending" aria-label={t('Attachments')}>
          {docs.map((d) => (
            <li key={`doc-${d.name}`}>
              <span className="file md">{d.name}</span>
              <button
                className="quiet"
                aria-label={t('Edit {name}', { name: d.name })}
                onClick={() => {
                  setPasting(d)
                  showPaste()
                }}
              >
                {t('Edit')}
              </button>
              <button className="quiet" onClick={() => setDocs((x) => x.filter((y) => y !== d))}>
                {t('Remove')}
              </button>
            </li>
          ))}
          {files.map((f) => (
            <li key={f.path}>
              <span className="file">{f.name}</span>
              <button className="quiet" onClick={() => removeFile(f)}>
                {t('Remove')}
              </button>
            </li>
          ))}
          {uploads.map((u) => (
            <li key={u.key} className={u.error ? 'failed' : undefined}>
              <span className="file">{u.name}</span>
              {u.error ? (
                <span className="error">{u.error}</span>
              ) : (
                <progress max={u.total || 1} value={u.sent} aria-label={t('Uploading {name}', { name: u.name })} />
              )}
              <button className="quiet" onClick={() => cancelUpload(u)}>
                {u.error ? t('Dismiss') : t('Cancel')}
              </button>
            </li>
          ))}
        </ul>
      )}
      {unkept && (
        <p className="hint" role="status">
          {t('The Markdown attachments are too large for this browser to keep: publish before you reload or close the page.')}
        </p>
      )}
      {pasteOpen && (
        <PasteDocument
          initial={pasting}
          taken={attached.filter((n) => n !== pasting.name)}
          onSave={saveDoc}
          onClose={() => hidePaste()}
        />
      )}
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
      <div className="bar" hidden={folded}>
        {mobile ? (
          <IconButton icon="attachment" label={t('Attach files')} onClick={() => fileInput.current?.click()} />
        ) : (
          <button className="quiet" onClick={() => fileInput.current?.click()}>
            {t('Attach files')}
          </button>
        )}
        <IconButton icon="paste" label={t('Paste as attachment')} onClick={pasteAttachment} />
        <input
          ref={fileInput}
          type="file"
          multiple
          hidden
          onChange={(e) => {
            if (e.target.files) add(e.target.files)
            e.target.value = ''
          }}
        />
        {!expanded && (
          <>
            {mobile ? (
              // Its preview is in the full editor.
              <IconButton
                icon="tag"
                label={details ? t('Hide summary and tags') : t('Add a summary and tags')}
                aria-pressed={details}
                onClick={() => setDetails((d) => !d)}
              />
            ) : (
              <>
                <button className="quiet" onClick={() => setDetails((d) => !d)} aria-expanded={details}>
                  {details ? t('Hide summary and tags') : t('Add a summary and tags')}
                </button>
                <button className="quiet" onClick={togglePreview} aria-pressed={preview !== null}>
                  {preview !== null ? t('Edit') : t('Preview')}
                </button>
              </>
            )}
            <IconButton
              icon="expand"
              label={t('Open the full editor, with a live preview')}
              onClick={() => {
                setPreview(null)
                expand()
              }}
            />
          </>
        )}
        {mentions.length > 0 && <span className="hint">{t('Mentions {list}', { list: mentions.map((m) => `@${m}`).join(', ') })}</span>}
        <span className="spacer" />
        {(hasContent || s.draft) && (
          <button className="quiet" onClick={discard}>
            {t('Discard')}
          </button>
        )}
        <button className="publish" onClick={publish} disabled={!hasContent || busy || uploading} title="Ctrl+Enter">
          {uploading ? t('Uploading…') : busy ? t('Publishing…') : t('Publish')}
        </button>
      </div>
    </section>
  )
}
