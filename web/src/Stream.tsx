// A channel's posts, oldest first, kept current by live events and "since N" catch-up.
import { useCallback, useEffect, useImperativeHandle, useLayoutEffect, useRef, useState, type Ref } from 'react'
import { api, ApiError, type Post as PostT } from './api'
import { Post, type PostContext } from './Post'
import { plural, t } from './i18n'

export interface StreamHandle {
  /** Something was published in this channel up to `seq`: fetch what's missing. */
  catchUp: (seq: number) => void
  /** Posts shown changed in place (moved away): fetch them again. */
  reload: () => void
  reveal: (id: string) => boolean
  /** A post shown here changed (edited): show this copy. */
  update: (p: PostT) => void
}

const PAGE = 50

export function Stream({
  channel,
  ctx,
  ref,
  onError,
  onRead,
}: {
  channel: string
  ctx: Omit<PostContext, 'postById'>
  ref: Ref<StreamHandle>
  onError: (m: string) => void
  /** The newest post is in view, on a page that is seen: read up to `seq` (D27). */
  onRead?: (seq: number) => void
}) {
  const [posts, setPosts] = useState<PostT[]>([])
  const [loaded, setLoaded] = useState(false)
  const [earliest, setEarliest] = useState(true)
  const [unseen, setUnseen] = useState(0)
  const [highlight, setHighlight] = useState<string | null>(null)
  const box = useRef<HTMLDivElement>(null)
  const last = useRef(0)
  const busy = useRef(false)
  const pinned = useRef(true) // following the newest posts
  const restore = useRef<number | null>(null)
  const ready = useRef(false)
  const pending = useRef(0) // the newest seq announced while loading
  const onReadRef = useRef(onRead)
  useEffect(() => {
    onReadRef.current = onRead
  })
  // Read when following the newest posts on a page in view; scrolled up, or in a hidden tab,
  // the channel stays new.
  const read = useCallback(() => {
    if (ready.current && pinned.current && last.current > 0 && document.visibilityState === 'visible')
      onReadRef.current?.(last.current)
  }, [])
  useEffect(() => {
    document.addEventListener('visibilitychange', read)
    return () => document.removeEventListener('visibilitychange', read)
  }, [read])

  useEffect(() => {
    let gone = false
    setPosts([])
    setLoaded(false)
    setUnseen(0)
    last.current = 0
    ready.current = false
    pending.current = 0
    pinned.current = true
    api
      .newest(channel, undefined, PAGE)
      .then((l) => {
        if (gone) return
        setPosts(l.posts)
        setEarliest(l.posts.length === 0 || l.posts[0].seq <= 1)
        last.current = l.posts.length ? l.posts[l.posts.length - 1].seq : 0
        ready.current = true
        setLoaded(true)
        read()
        if (pending.current > last.current) catchUpRef.current(pending.current)
      })
      .catch((e: ApiError) => !gone && onError(e.message))
    return () => {
      gone = true
    }
  }, [channel, onError, read])

  const catchUp = useCallback(
    async (seq: number) => {
      if (!ready.current) {
        pending.current = Math.max(pending.current, seq)
        return
      }
      if (busy.current || seq <= last.current) return
      busy.current = true
      try {
        while (last.current < seq) {
          const l = await api.after(channel, last.current)
          if (l.posts.length === 0) break
          last.current = l.posts[l.posts.length - 1].seq
          setPosts((ps) => [...ps, ...l.posts.filter((p) => !ps.some((q) => q.id === p.id))])
          if (!pinned.current) setUnseen((n) => n + l.posts.length)
          seq = Math.max(seq, l.last_seq)
        }
        read()
      } catch (e) {
        onError((e as ApiError).message)
      } finally {
        busy.current = false
      }
    },
    [channel, onError, read],
  )
  const catchUpRef = useRef(catchUp)
  const postsRef = useRef(posts)
  useEffect(() => {
    catchUpRef.current = catchUp
    postsRef.current = posts
  })

  const reload = useCallback(async () => {
    const shown = postsRef.current
    if (!ready.current || !shown.length) return
    try {
      const out: PostT[] = []
      let after = shown[0].seq - 1
      while (after < last.current) {
        const l = await api.after(channel, after)
        if (l.posts.length === 0) break
        out.push(...l.posts)
        after = l.posts[l.posts.length - 1].seq
      }
      last.current = Math.max(last.current, after)
      setPosts(out)
    } catch (e) {
      onError((e as ApiError).message)
    }
  }, [channel, onError])

  const reveal = useCallback(
    (id: string) => {
      const el = document.getElementById(`post-${id}`)
      if (!el) return false
      el.scrollIntoView({ block: 'center', behavior: matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth' })
      setHighlight(id)
      window.setTimeout(() => setHighlight((h) => (h === id ? null : h)), 2400)
      return true
    },
    [],
  )

  const update = useCallback((p: PostT) => setPosts((ps) => ps.map((q) => (q.id === p.id ? p : q))), [])

  useImperativeHandle(ref, () => ({ catchUp, reload, reveal, update }), [catchUp, reload, reveal, update])

  // Keep the newest post in view while following; keep the reading position after loading
  // earlier posts.
  useLayoutEffect(() => {
    const el = box.current
    if (!el) return
    if (restore.current !== null) {
      el.scrollTop = el.scrollHeight - restore.current
      restore.current = null
    } else if (pinned.current) {
      el.scrollTop = el.scrollHeight
    }
  }, [posts])

  const onScroll = () => {
    const el = box.current
    if (!el) return
    const was = pinned.current
    pinned.current = el.scrollHeight - el.scrollTop - el.clientHeight < 80
    if (pinned.current) setUnseen(0)
    if (pinned.current && !was) read()
  }

  const earlier = async () => {
    if (!posts.length) return
    try {
      const l = await api.newest(channel, posts[0].seq, PAGE)
      restore.current = box.current ? box.current.scrollHeight - box.current.scrollTop : null
      setEarliest(l.posts.length < PAGE || l.posts[0].seq <= 1)
      setPosts((ps) => [...l.posts, ...ps])
    } catch (e) {
      onError((e as ApiError).message)
    }
  }

  const toNewest = () => {
    const el = box.current
    if (el) el.scrollTop = el.scrollHeight
    setUnseen(0)
    pinned.current = true
    read()
  }

  const byId = new Map(posts.map((p) => [p.id, p]))
  const full: PostContext = { ...ctx, postById: (id) => byId.get(id) }

  return (
    <div className="stream" ref={box} onScroll={onScroll} aria-busy={!loaded}>
      <div className="stream-inner">
        {loaded && !earliest && (
          <button className="earlier" onClick={earlier}>
            {t('Show earlier posts')}
          </button>
        )}
        {loaded && posts.length === 0 && (
          <div className="empty">
            <p>{t('Nothing has been posted in {channel} yet.', { channel })}</p>
            <p>{t('Write the first post below: what you’re working on, or something others should know.')}</p>
          </div>
        )}
        <div role="feed" aria-label={t('Posts in {channel}', { channel })}>
          {posts.map((p) => (
            <Post key={p.id} p={p} ctx={full} highlighted={highlight === p.id} />
          ))}
        </div>
      </div>
      {unseen > 0 && (
        <button className="unseen" onClick={toNewest}>
          {plural(unseen, '{n} new post', '{n} new posts')}
        </button>
      )}
    </div>
  )
}
