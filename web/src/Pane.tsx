// The side pane, in tabs: the channel's scratchpad, about the channel, and whatever was opened
// last (a note or document, a file, a profile, a post that isn't loaded, a form).
import { useEffect, useState } from 'react'
import { api, ApiError, encodePath, type Note, type Post as PostT, type PostVersion, type Profile } from './api'
import { Html, type Opener } from './Html'
import { ZoomableImage } from './ImageViewer'
import { Post, type PostContext } from './Post'
import { full, when } from './time'
import { t } from './i18n'

export type PaneView =
  | { kind: 'scratchpad' }
  | { kind: 'note'; path: string }
  | { kind: 'document'; path: string }
  | { kind: 'file'; url: string; name: string }
  | { kind: 'profile'; handle: string }
  | { kind: 'post'; id: string }
  | { kind: 'conversation'; id: string }
  | { kind: 'channel' }
  | { kind: 'wiki' }
  | { kind: 'move'; post: PostT }
  | { kind: 'remove'; post: PostT }
  | { kind: 'delete'; post: PostT }
  | { kind: 'versions'; post: PostT }
  | { kind: 'new-channel' }
  | { kind: 'settings' }
  | { kind: 'flags' }

/** What the last tab holds: anything opened, as opposed to the channel's own tabs. */
export type ItemView = Exclude<PaneView, { kind: 'scratchpad' } | { kind: 'channel' } | { kind: 'wiki' }>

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
        <ZoomableImage src={url} alt={name} />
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

/** A post's earlier versions, the latest first: what it said before each edit (D17). */
export function VersionsView({ post, open }: { post: PostT; open: Opener }) {
  const [r, err] = useLoad<{ versions: PostVersion[] }>(() => api.versions(post.id), [post.id, post.revision])
  const list = r ? [...r.versions].reverse() : []
  return (
    <div className="reader versions">
      <header>
        <h2>{t('Post {seq} in {channel}, by {author}', { seq: post.seq, channel: post.channel, author: post.author })}</h2>
        {post.deleted && (
          <p className="hint">
            {post.deleted_by
              ? t('Deleted by {who}, an administrator, {when}. What it said:', { who: post.deleted_by, when: full(post.deleted) })
              : t('Deleted by its author {when}. What it said:', { when: full(post.deleted) })}
          </p>
        )}
        {post.edited && !post.deleted && (
          <p className="hint">
            {t('Edited {when}. What it said before each edit:', { when: full(post.edited) })}
          </p>
        )}
      </header>
      {err && <p role="alert" className="error">{err}</p>}
      {r && list.length === 0 && <p className="hint">{t('No earlier versions.')}</p>}
      {list.map((v, i) =>
        v.missing ? (
          <p key={v.path} className="hint">
            {t('{path} isn’t in the vault (any more).', { path: v.path })}
          </p>
        ) : (
          <details key={v.path} className="version" open={i === 0}>
            <summary>
              {t('Version {n}', { n: v.version ?? '?' })}
              {v.written && (
                <>
                  {', '}
                  <time dateTime={v.written} title={full(v.written)}>
                    {when(v.written)}
                  </time>
                </>
              )}
            </summary>
            {v.rationale && <p className="rationale">{v.rationale}</p>}
            {v.summary && <p className="summary">{v.summary}</p>}
            {v.html && <Html html={v.html} open={open} />}
            {v.tags && v.tags.length > 0 && <p className="hint">{v.tags.map((tag) => `#${tag}`).join(' ')}</p>}
            <p className="hint">
              <a
                href={`/vault/${encodePath(v.path)}`}
                onClick={(e) => {
                  e.preventDefault()
                  open.note(v.path)
                }}
              >
                {v.path}
              </a>
            </p>
          </details>
        ),
      )}
    </div>
  )
}
