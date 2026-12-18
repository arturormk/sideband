// Deleting a post's attachments for good (D19): anyone may, for a file that must not stay
// (sensitive information, for instance). The file leaves the vault without going to its trash,
// and the post and its earlier versions stop naming it; the post says who deleted an attachment
// and when, not which.
import { useState } from 'react'
import { api, ApiError, type Attachment, type Post as PostT } from './api'
import { t } from './i18n'

export function RemoveAttachments({ post, onRemoved }: { post: PostT; onRemoved: (p: PostT) => void }) {
  const [asking, setAsking] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [done, setDone] = useState<string[]>([])

  const remove = async (a: Attachment) => {
    setError(null)
    setBusy(true)
    try {
      const p = await api.removeAttachment(post.id, a.path)
      setDone((d) => [...d, a.name])
      setAsking(null)
      onRemoved(p)
    } catch (err) {
      setError((err as ApiError).message)
    } finally {
      setBusy(false)
    }
  }

  return (
    <div className="channel-form remove-attachments">
      <p>
        {t('Post {seq} in', { seq: post.seq })} <strong className="channel-name">{post.channel}</strong>{' '}
        {t('by {who}', { who: post.author })}.
      </p>
      <p className="hint">
        {t('A deleted attachment is gone for good: it doesn’t go to the vault’s trash, and the post and its earlier versions no longer name it. The post says who deleted an attachment, and when, not which. Copies in backups are removed by an administrator.')}
      </p>
      {post.attachments.length === 0 && <p>{t('The post has no attachments left.')}</p>}
      <ul className="files">
        {post.attachments.map((a) => (
          <li key={a.path}>
            <span className="file">{a.name}</span>{' '}
            {asking === a.path ? (
              <span className="confirm" role="group" aria-label={t('Delete {name} for good?', { name: a.name })}>
                <strong>{t('Delete {name} for good?', { name: a.name })}</strong>{' '}
                <button className="danger" disabled={busy} onClick={() => remove(a)} autoFocus>
                  {t('Delete the file')}
                </button>{' '}
                <button className="quiet" disabled={busy} onClick={() => setAsking(null)}>
                  {t('Keep the file')}
                </button>
              </span>
            ) : (
              <button className="quiet danger" disabled={busy} onClick={() => setAsking(a.path)}>
                {t('Delete')}
              </button>
            )}
          </li>
        ))}
      </ul>
      {done.length > 0 && (
        <p role="status">{t('Deleted: {list}.', { list: done.join(', ') })}</p>
      )}
      {error && (
        <p role="alert" className="error">
          {error}
        </p>
      )}
    </div>
  )
}
