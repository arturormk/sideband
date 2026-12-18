// The side pane: the scratchpad, or something opened from the stream (a note or document,
// a file, a profile, a post that isn't loaded).
import { useEffect, useState } from 'react'
import { api, ApiError, encodePath, type Note, type Post as PostT, type Profile } from './api'
import { Html, type Opener } from './Html'
import { Post, type PostContext } from './Post'
import { full } from './time'
import { t } from './i18n'

export type PaneView =
  | { kind: 'scratchpad' }
  | { kind: 'note'; path: string }
  | { kind: 'file'; url: string; name: string }
  | { kind: 'profile'; handle: string }
  | { kind: 'post'; id: string }
  | { kind: 'channel'; name: string }
  | { kind: 'move'; post: PostT }
  | { kind: 'new-channel' }
  | { kind: 'settings' }

function useLoad<T>(f: () => Promise<T>, deps: unknown[]): [T | null, string | null] {
  const [v, setV] = useState<T | null>(null)
  const [err, setErr] = useState<string | null>(null)
  useEffect(() => {
    let gone = false
    setV(null)
    setErr(null)
    f()
      .then((x) => !gone && setV(x))
      .catch((e: ApiError) => !gone && setErr(e.status === 404 ? t('This isn’t in the vault (any more).') : e.message))
    return () => {
      gone = true
    }
  }, deps)
  return [v, err]
}

export function NoteView({ path, open }: { path: string; open: Opener }) {
  const [n, err] = useLoad<Note>(() => api.note(path), [path])
  return (
    <article className="reader">
      <header>
        <h2 className="path">{path.split('/').pop()?.replace(/\.md$/i, '')}</h2>
        <p className="hint">{path.split('/').slice(0, -1).join('/')}</p>
      </header>
      {err && <p role="alert" className="error">{err}</p>}
      {n && <Html html={n.html} open={open} className="document" />}
    </article>
  )
}

export function FileView({ url, name }: { url: string; name: string }) {
  const ext = name.split('.').pop()?.toLowerCase() ?? ''
  const image = ['png', 'jpg', 'jpeg', 'gif', 'webp', 'avif', 'svg'].includes(ext)
  return (
    <article className="reader file-view">
      <header>
        <h2 className="path">{name}</h2>
        <p>
          <a href={`${url}${url.includes('?') ? '&' : '?'}download`} download={name}>
            {t('Download')}
          </a>{' '}
          <a href={url} target="_blank" rel="noopener">
            {t('Open in a new tab')}
          </a>
        </p>
      </header>
      {image ? (
        <img src={url} alt={name} className="full-image" />
      ) : ext === 'pdf' ? (
        // Served with Sideband's sandboxing CSP (D12); the browser's own PDF viewer.
        <iframe src={url} title={name} className="pdf-frame" />
      ) : (
        <p className="hint">{t('This file can’t be shown here. Download it to open it.')}</p>
      )}
    </article>
  )
}

export function ProfileView({ handle, open }: { handle: string; open: Opener }) {
  const [p, err] = useLoad<Profile>(() => api.profile(handle), [handle])
  return (
    <article className="reader">
      {err && <p role="alert" className="error">{err}</p>}
      {p && (
        <>
          <header>
            <h2 className={`who ${p.kind}`}>{p.handle}</h2>
            <p className="hint">
              {p.kind === 'service'
                ? t('An agent or service, here since {date}', { date: full(p.joined) })
                : t('A person, here since {date}', { date: full(p.joined) })}
            </p>
          </header>
          {p.profile ? (
            <Html html={p.profile_html} open={open} className="document" />
          ) : (
            <p className="hint">
              {t('No profile yet. It’s the note')}{' '}
              <a href={`/vault/${encodePath(p.path)}`} onClick={(e) => { e.preventDefault(); open.note(p.path) }}>
                {p.path}
              </a>
              {t(', edited in the vault (Obsidian, for instance).')}
            </p>
          )}
        </>
      )}
    </article>
  )
}

export function PostView({ id, ctx }: { id: string; ctx: Omit<PostContext, 'postById'> }) {
  const [p, err] = useLoad<PostT>(() => api.post(id), [id])
  return (
    <div className="reader">
      {err && <p role="alert" className="error">{err}</p>}
      {p && <Post p={p} ctx={{ ...ctx, postById: () => undefined }} />}
    </div>
  )
}
