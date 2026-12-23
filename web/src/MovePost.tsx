// Moving a post to another channel (D14): anyone may, the replies in its channel go along, and
// its old place keeps a note saying where it went and who moved it.
import { useState, type FormEvent } from 'react'
import { api, ApiError, type Channel, type MoveResult, type Post as PostT } from './api'
import { go } from './route'
import { plural, t } from './i18n'
import { byName } from './layout'

export function MovePost({
  post,
  channels,
  label = (name) => name,
}: {
  post: PostT
  channels: Channel[]
  /** The name the participant gives a channel (D24). */
  label?: (name: string) => string
}) {
  const targets = channels
    .filter((c) => !c.archived && c.name !== post.channel)
    .sort((a, b) => byName(label(a.name), label(b.name)))
  const [to, setTo] = useState(targets[0]?.name ?? '')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [done, setDone] = useState<MoveResult | null>(null)
  const what = post.summary || (post.body ?? '').trim().split('\n')[0] || t('post {seq}', { seq: post.seq })

  const move = async (e: FormEvent) => {
    e.preventDefault()
    setError(null)
    setBusy(true)
    try {
      setDone(await api.movePost(post.id, to))
    } catch (err) {
      setError((err as ApiError).message)
    } finally {
      setBusy(false)
    }
  }

  if (done) {
    const n = done.moved.length
    const url = `/c/${encodeURIComponent(done.channel)}`
    return (
      <div className="channel-form" role="status">
        <p>
          {n === 1 ? t('The post was moved to') : plural(n - 1, 'The post and {n} post about it were moved to', 'The post and {n} posts about it were moved to')}{' '}
          <strong className="channel-name">{done.channel}</strong>.
        </p>
        <div className="entry-actions">
          <button type="button" className="quiet" onClick={() => go(url)}>
            {t('Go to {channel}', { channel: done.channel })}
          </button>
        </div>
      </div>
    )
  }
  if (!targets.length) {
    return <p className="hint">{t('There is no other open channel to move it to. Make one with the + next to “Channels”.')}</p>
  }
  return (
    <form className="channel-form" onSubmit={move}>
      <p>
        {t('Post {seq} in', { seq: post.seq })} <strong className="channel-name">{post.channel}</strong>{' '}
        {t('by {who}', { who: post.author })}:
      </p>
      <blockquote className="quoted">{what.length > 160 ? `${what.slice(0, 160)}…` : what}</blockquote>
      <label>
        {t('Move it to')}
        <select value={to} onChange={(e) => setTo(e.target.value)} autoFocus>
          {targets.map((c) => (
            <option key={c.name} value={c.name}>
              {label(c.name)}
              {label(c.name) !== c.name ? ` [${c.name}]` : ''}
              {c.topic ? ` (${c.topic})` : ''}
            </option>
          ))}
        </select>
      </label>
      <p className="hint">
        {t('Posts about it in {channel}, and posts about those, move with it. It keeps its id, so links and posts about it elsewhere still find it. Where it was, a note says where it went and who moved it.', { channel: post.channel })}
      </p>
      {error && <p role="alert" className="error">{error}</p>}
      <div className="entry-actions">
        <button type="submit" disabled={busy || !to}>
          {t('Move the post')}
        </button>
      </div>
    </form>
  )
}
