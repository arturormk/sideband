// Deleting one of your own posts (D20), or, as an administrator, someone else's (D36). Its place in the channel stays, as a note saying it was
// deleted. What it said is either kept in its earlier versions, or deleted for good with its
// earlier versions and attachments (sensitive information, for instance).
import { useState, type FormEvent } from 'react'
import { api, ApiError, type Post as PostT } from './api'
import { t } from './i18n'

type History = 'keep' | 'erase'

export function DeletePost({ post, me, onDeleted }: { post: PostT; me: string; onDeleted: (p: PostT) => void }) {
  // A post deleted keeping its history can still be deleted for good.
  const only: History | null = post.deleted ? 'erase' : null
  const [history, setHistory] = useState<History>(only ?? 'keep')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [done, setDone] = useState<History | null>(null)
  const what = post.summary || (post.body ?? '').trim().split('\n')[0] || t('post {seq}', { seq: post.seq })

  const remove = async (e: FormEvent) => {
    e.preventDefault()
    setError(null)
    setBusy(true)
    try {
      const p = await api.deletePost(post.id, history)
      setDone(history)
      onDeleted(p)
    } catch (err) {
      setError((err as ApiError).message)
    } finally {
      setBusy(false)
    }
  }

  if (done === 'keep') {
    return <p role="status">{t('The post was deleted. What it said is kept in its earlier versions.')}</p>
  }
  if (done === 'erase' || post.erased) {
    return <p role="status">{t('The post was deleted for good.')}</p>
  }
  return (
    <form className="channel-form delete-post" onSubmit={remove}>
      <p>
        {t('Post {seq} in', { seq: post.seq })} <strong className="channel-name">{post.channel}</strong>
        {post.deleted ? `, ${t('deleted, its history kept')}.` : ':'}
      </p>
      {post.author !== me && (
        <p className="notice">{t('{author} wrote this post. You can delete it as an administrator.', { author: post.author })}</p>
      )}
      {!post.deleted && <blockquote className="quoted">{what.length > 160 ? `${what.slice(0, 160)}…` : what}</blockquote>}
      <p className="hint">
        {t('Its place in the channel stays, saying you deleted it and when, so replies still find what they answered.')}
      </p>
      <fieldset>
        <legend>{t('What it said')}</legend>
        {!only && (
          <label className="choice">
            <input type="radio" name="history" value="keep" checked={history === 'keep'} onChange={() => setHistory('keep')} />
            <span>
              <strong>{t('Keep it in its history')}</strong>
              <span className="hint">
                {t('The channel no longer shows it, but its earlier versions keep what it said, attachments included; anyone can still open them.')}
              </span>
            </span>
          </label>
        )}
        <label className="choice">
          <input type="radio" name="history" value="erase" checked={history === 'erase'} onChange={() => setHistory('erase')} />
          <span>
            <strong>{t('Delete it for good')}</strong>
            <span className="hint">
              {t('Its text, its earlier versions and its attachments are deleted for good: not to the vault’s trash, and nothing can bring them back. For sensitive information. Copies in backups are removed by an administrator.')}
            </span>
          </span>
        </label>
      </fieldset>
      {error && <p role="alert" className="error">{error}</p>}
      <div className="entry-actions">
        <button type="submit" className="danger" disabled={busy}>
          {history === 'erase' ? t('Delete the post for good') : t('Delete the post')}
        </button>
      </div>
    </form>
  )
}
