// A post's conversation in the side pane: an outline to find posts by, not to read them in.
// The channel's timeline stays the way posts are read; choosing a post here shows it there.
import { useEffect, useState } from 'react'
import { api, ApiError, type Post as PostT } from './api'
import { plural, t, wordCount } from './i18n'
import { full, when } from './time'

/** Replies indent this many levels at most; deeper ones line up with the last. */
const DEPTH = 4

export function ConversationView({
  id,
  version,
  channel,
  onJump,
}: {
  /** The post it was opened from (give the view a key by it: a new post starts afresh). */
  id: string
  /** Changes when posts may have changed: the conversation loads again. */
  version: number
  /** The channel shown beside it: posts elsewhere say where they are. */
  channel: string | null
  onJump: (p: PostT) => void
}) {
  const [conv, setConv] = useState<{ root: string; posts: PostT[]; truncated: boolean } | null>(null)
  const [err, setErr] = useState<string | null>(null)
  const [at, setAt] = useState(id)
  useEffect(() => {
    let gone = false
    api
      .conversation(id)
      .then((c) => {
        if (gone) return
        setConv(c)
        setErr(null)
      })
      .catch((e: ApiError) => !gone && setErr(e.status === 404 ? t('This isn’t in the vault (any more).') : e.message))
    return () => {
      gone = true
    }
  }, [id, version])

  const rows = conv ? outline(conv.root, conv.posts) : []
  return (
    <div className="reader conversation">
      <header>
        <h2>{t('Conversation')}</h2>
        {conv && (
          <p className="hint">
            {plural(conv.posts.length, '{n} post', '{n} posts')}
            {'. '}
            {t('Choose one to show it in its channel.')}
          </p>
        )}
      </header>
      {err && <p role="alert" className="error">{err}</p>}
      <ol className="outline">
        {rows.map(({ p, depth }) => (
          <li key={p.id} style={{ '--depth': Math.min(depth, DEPTH) } as React.CSSProperties}>
            <button
              className="entry"
              aria-current={p.id === at ? 'true' : undefined}
              onClick={() => {
                setAt(p.id)
                onJump(p)
              }}
            >
              <span className="line">
                <span className="by">{p.author}</span>
                <time dateTime={p.published} title={full(p.published)}>
                  {when(p.published)}
                </time>
                {p.channel !== channel && <span className="where">{p.channel}</span>}
              </span>
              <span className="gist">{gist(p)}</span>
            </button>
          </li>
        ))}
      </ol>
      {conv?.truncated && <p className="hint">{t('This conversation is too long to show whole.')}</p>}
    </div>
  )
}

/** What a post is about, in a line or two: its rationale, else its summary, else its length. */
function gist(p: PostT): string {
  if (p.deleted_by)
    return p.erased
      ? t('Deleted for good by {who}, an administrator', { who: p.deleted_by })
      : t('Deleted by {who}, an administrator', { who: p.deleted_by })
  if (p.erased) return t('Deleted for good by its author')
  if (p.deleted) return t('Deleted by its author')
  const text = p.rationale?.trim() || p.summary?.trim()
  if (text) return text
  const parts = []
  if (p.words) parts.push(wordCount(p.words))
  if (p.attachments.length) parts.push(plural(p.attachments.length, '{n} attachment', '{n} attachments'))
  return parts.join(', ')
}

/** The posts in reading order, each under the one it replies to (posts come oldest first). */
function outline(root: string, posts: PostT[]): { p: PostT; depth: number }[] {
  const ids = new Set(posts.map((p) => p.id))
  const children = new Map<string, PostT[]>()
  const tops: PostT[] = []
  for (const p of posts) {
    if (p.id !== root && p.reply_to && ids.has(p.reply_to)) {
      children.set(p.reply_to, [...(children.get(p.reply_to) ?? []), p])
    } else tops.push(p)
  }
  const out: { p: PostT; depth: number }[] = []
  const seen = new Set<string>()
  const walk = (p: PostT, depth: number) => {
    if (seen.has(p.id)) return
    seen.add(p.id)
    out.push({ p, depth })
    for (const c of children.get(p.id) ?? []) walk(c, depth + 1)
  }
  for (const p of tops) walk(p, 0)
  return out
}
