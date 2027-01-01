// What writing a post and editing one share: the Markdown source beside its preview, rendered
// by the server as the stream renders it (D12), and the summary, rationale and tags.
import { useEffect, useRef, useState, type ClipboardEvent, type KeyboardEvent, type ReactNode, type Ref } from 'react'
import { api, ApiError, type Kind } from './api'
import { Html, type Opener } from './Html'
import { t } from './i18n'
import { useMobile } from './mobile'

/** The handles a body mentions (`@handle`), those of participants only. */
export function mentionsIn(body: string, kinds: Map<string, Kind>): string[] {
  return [...new Set([...body.matchAll(/(?:^|[^\w@])@([a-z][a-z0-9_-]{1,31})/g)].map((m) => m[1]))].filter((h) =>
    kinds.has(h),
  )
}

/** Tags as typed: separated by spaces or commas, `#` optional. */
export function tagsIn(s: string): string[] {
  return s
    .split(/[\s,]+/)
    .map((tag) => tag.replace(/^#/, ''))
    .filter(Boolean)
}

/** The server's rendering of `body`, a moment after typing stops. */
function usePreview(body: string, channel: string, on: boolean, wiki: boolean) {
  const [html, setHtml] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const first = useRef(true)
  useEffect(() => {
    if (!on) return
    let gone = false
    const timer = window.setTimeout(
      () => {
        first.current = false
        api
          .render(body, channel, wiki)
          .then((r) => {
            if (gone) return
            setHtml(r.html)
            setError(null)
          })
          .catch((e: ApiError) => !gone && setError(e.message))
      },
      first.current ? 0 : 300,
    )
    return () => {
      gone = true
      window.clearTimeout(timer)
    }
  }, [body, channel, on, wiki])
  return { html, error }
}

type Layout = 'split' | 'source' | 'preview'
const LAYOUT_KEY = 'sideband.editor-layout'

function savedLayout(): Layout {
  const v = localStorage.getItem(LAYOUT_KEY)
  return v === 'source' || v === 'preview' ? v : 'split'
}

/** Source and preview side by side (or one of them), filling the space it is given. */
export function SplitEditor({
  value,
  onChange,
  channel,
  open,
  placeholder,
  label,
  onKeyDown,
  onPaste,
  textRef,
  tools,
  wiki = false,
}: {
  value: string
  onChange: (v: string) => void
  channel: string
  open: Opener
  placeholder?: string
  label: string
  onKeyDown?: (e: KeyboardEvent) => void
  onPaste?: (e: ClipboardEvent) => void
  textRef?: Ref<HTMLTextAreaElement>
  /** Buttons that write in the source, shown while it is. */
  tools?: ReactNode
  /** A wiki page's source: the preview resolves links from the wiki (D26). */
  wiki?: boolean
}) {
  // Side by side needs a wide screen: on a phone, the source or its preview.
  const mobile = useMobile()
  const [chosen, setLayoutState] = useState<Layout>(savedLayout)
  const layout = mobile && chosen === 'split' ? 'source' : chosen
  const setLayout = (l: Layout) => {
    setLayoutState(l)
    if (l === 'split') localStorage.removeItem(LAYOUT_KEY)
    else localStorage.setItem(LAYOUT_KEY, l)
  }
  const { html, error } = usePreview(value, channel, layout !== 'source', wiki)
  const shown = useRef<HTMLDivElement>(null)

  // The preview follows the source's scrolling, in proportion.
  const follow = (e: { currentTarget: HTMLTextAreaElement }) => {
    const src = e.currentTarget
    const dst = shown.current
    if (!dst || layout !== 'split') return
    const range = src.scrollHeight - src.clientHeight
    dst.scrollTop = range > 0 ? (src.scrollTop / range) * (dst.scrollHeight - dst.clientHeight) : 0
  }

  const choices: [Layout, string][] = [
    ['source', t('Source')],
    ...(mobile ? [] : [['split', t('Side by side')] as [Layout, string]]),
    ['preview', t('Preview')],
  ]
  return (
    <div className={`split-editor ${layout}`}>
      {tools && layout !== 'preview' && <div className="editor-tools">{tools}</div>}
      <div className="layout-choice" role="group" aria-label={t('Show')}>
        {choices.map(([l, name]) => (
          <button key={l} className="quiet" aria-pressed={layout === l} onClick={() => setLayout(l)}>
            {name}
          </button>
        ))}
      </div>
      {layout !== 'preview' && (
        <textarea
          ref={textRef}
          className="source"
          value={value}
          placeholder={placeholder}
          aria-label={label}
          spellCheck
          onChange={(e) => onChange(e.target.value)}
          onKeyDown={onKeyDown}
          onPaste={onPaste}
          onScroll={follow}
        />
      )}
      {layout !== 'source' && (
        <div className="shown" ref={shown} aria-label={t('Preview')} aria-live="off">
          {error ? (
            <p role="alert" className="error">
              {error}
            </p>
          ) : value.trim() === '' ? (
            <p className="hint">{t('Nothing to preview.')}</p>
          ) : (
            html !== null && <Html html={html} open={open} />
          )}
        </div>
      )}
    </div>
  )
}

export interface DetailValues {
  summary: string
  rationale: string
  tags: string
}

/** Summary, rationale and tags. */
export function DetailFields({
  v,
  set,
  onKeyDown,
}: {
  v: DetailValues
  set: (k: keyof DetailValues, value: string) => void
  onKeyDown?: (e: KeyboardEvent) => void
}) {
  return (
    <div className="details">
      <label>
        <span className="label-line">
          {t('Summary')} <span className="hint">{t('what others need to know, in a sentence or two')}</span>
        </span>
        <textarea rows={2} value={v.summary} onChange={(e) => set('summary', e.target.value)} onKeyDown={onKeyDown} />
      </label>
      <label>
        <span className="label-line">
          {t('Rationale')} <span className="hint">{t('why this is worth posting')}</span>
        </span>
        <input value={v.rationale} onChange={(e) => set('rationale', e.target.value)} onKeyDown={onKeyDown} />
      </label>
      <label>
        <span className="label-line">
          {t('Tags')} <span className="hint">{t('separated by spaces')}</span>
        </span>
        <input value={v.tags} onChange={(e) => set('tags', e.target.value)} spellCheck={false} onKeyDown={onKeyDown} />
      </label>
    </div>
  )
}
