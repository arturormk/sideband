// What happened lately, anywhere: the newest posts of every channel, newest first. Read-only:
// a post is written in its channel, and "Post about this" goes there.
import { useCallback, useEffect, useImperativeHandle, useRef, useState, type Ref } from 'react'
import { api, ApiError, type Post as PostT } from './api'
import { Post, type PostContext } from './Post'
import { t } from './i18n'

export interface RecentHandle {
  /** Something was published: fetch the newest posts again. */
  refresh: () => void
  reveal: (id: string) => boolean
  /** A post shown here changed (edited): show this copy. */
  update: (p: PostT) => void
}

const PAGE = 50

/** Newest first: by publication time, then id, as the server orders them. */
function newestFirst(a: PostT, b: PostT): number {
  if (a.published !== b.published) return a.published < b.published ? 1 : -1
  return a.id < b.id ? 1 : a.id > b.id ? -1 : 0
}

/** Fresh copies replace what was shown (a post may have moved); new ones are added. */
function merge(have: PostT[], got: PostT[]): PostT[] {
  const byId = new Map(got.map((p) => [p.id, p]))
  const kept = have.map((p) => byId.get(p.id) ?? p)
  const ids = new Set(have.map((p) => p.id))
  return [...kept, ...got.filter((p) => !ids.has(p.id))].sort(newestFirst)
}

export function Recent({
  ctx,
  ref,
  onError,
}: {
  ctx: Omit<PostContext, 'postById'>
  ref: Ref<RecentHandle>
  onError: (m: string) => void
}) {
  const [posts, setPosts] = useState<PostT[]>([])
  const [loaded, setLoaded] = useState(false)
  const [oldest, setOldest] = useState(false)
  const [highlight, setHighlight] = useState<string | null>(null)
  const busy = useRef(false)

  const refresh = useCallback(() => {
    api
      .recent(undefined, PAGE)
      .then((l) => {
        setPosts((ps) => merge(ps, l.posts))
        if (!loaded) setOldest(l.posts.length < PAGE)
        setLoaded(true)
      })
      .catch((e: ApiError) => onError(e.message))
  }, [loaded, onError])

  useEffect(() => {
    let gone = false
    api
      .recent(undefined, PAGE)
      .then((l) => {
        if (gone) return
        setPosts(l.posts)
        setOldest(l.posts.length < PAGE)
        setLoaded(true)
      })
      .catch((e: ApiError) => !gone && onError(e.message))
    return () => {
      gone = true
    }
  }, [onError])

  const older = async () => {
    if (busy.current || !posts.length) return
    busy.current = true
    try {
      const l = await api.recent(posts[posts.length - 1].id, PAGE)
      setOldest(l.posts.length < PAGE)
      setPosts((ps) => merge(ps, l.posts))
    } catch (e) {
      onError((e as ApiError).message)
    } finally {
      busy.current = false
    }
  }

  const reveal = useCallback((id: string) => {
    const el = document.getElementById(`post-${id}`)
    if (!el) return false
    el.scrollIntoView({ block: 'center', behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' })
    setHighlight(id)
    window.setTimeout(() => setHighlight((h) => (h === id ? null : h)), 2400)
    return true
  }, [])

  const update = useCallback((p: PostT) => setPosts((ps) => ps.map((q) => (q.id === p.id ? p : q))), [])

  useImperativeHandle(ref, () => ({ refresh, reveal, update }), [refresh, reveal, update])

  const byId = new Map(posts.map((p) => [p.id, p]))
  const full: PostContext = { ...ctx, postById: (id) => byId.get(id) }

  return (
    <div className="stream recent" aria-busy={!loaded}>
      <div className="stream-inner">
        {loaded && posts.length === 0 && (
          <div className="empty">
            <p>{t('Nothing has been posted yet.')}</p>
            <p>{t('Posts from every channel show up here, the newest first.')}</p>
          </div>
        )}
        <div role="feed" aria-label={t('Recent posts in every channel')}>
          {posts.map((p) => (
            <Post key={p.id} p={p} ctx={full} highlighted={highlight === p.id} />
          ))}
        </div>
        {loaded && !oldest && posts.length > 0 && (
          <button className="earlier" onClick={older}>
            {t('Show older posts')}
          </button>
        )}
      </div>
    </div>
  )
}
