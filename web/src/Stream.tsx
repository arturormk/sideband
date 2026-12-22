// A channel's posts, oldest first, kept current by live events and "since N" catch-up.
import { useCallback, useEffect, useImperativeHandle, useLayoutEffect, useRef, useState, type Ref } from 'react'
import { api, ApiError, type Post as PostT } from './api'
import { Post, type PostContext } from './Post'
import { plural, t } from './i18n'
import { isMobile } from './mobile'

export interface StreamHandle {
  /** Something was published in this channel up to `seq`: fetch what's missing. */
  catchUp: (seq: number) => void
  /** Posts shown changed in place (moved away): fetch them again. */
  reload: () => void
  reveal: (id: string) => boolean
  /** Show post `seq` of this channel, loading earlier posts until it is there. */
  jump: (id: string, seq: number) => void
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
  covered = false,
  jumpTo,
  onJumped,
}: {
  channel: string
  ctx: Omit<PostContext, 'postById'>
  ref: Ref<StreamHandle>
  onError: (m: string) => void
  /** The newest post is in view, on a page that is seen: read up to `seq` (D27). */
  onRead?: (seq: number) => void
  /** Something covers the stream (the side pane, on a phone): nothing is being read. */
  covered?: boolean
  /** A post to show once the channel has loaded (opened from another channel's conversation). */
  jumpTo?: { id: string; seq: number } | null
  /** `jumpTo` was taken. */
  onJumped?: () => void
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
  const toReveal = useRef<string | null>(null) // a post to show once the posts loaded are drawn
  const ready = useRef(false)
  const pending = useRef(0) // the newest seq announced while loading
  const onReadRef = useRef(onRead)
  const coveredRef = useRef(covered)
  useEffect(() => {
    onReadRef.current = onRead
    coveredRef.current = covered
  })
  // Read when following the newest posts on a page in view; scrolled up, or in a hidden tab,
  // the channel stays new.
  const read = useCallback(() => {
    if (ready.current && pinned.current && last.current > 0 && !coveredRef.current && document.visibilityState === 'visible')
      onReadRef.current?.(last.current)
  }, [])
  useEffect(() => {
    document.addEventListener('visibilitychange', read)
    return () => document.removeEventListener('visibilitychange', read)
  }, [read])
  useEffect(() => {
    if (!covered) read()
  }, [covered, read])

  // On a phone the on-screen keyboard and the composer take height from the stream: what was at
  // its foot stays there.
  useEffect(() => {
    const el = box.current
    if (!el) return
    let height = el.clientHeight
    const ro = new ResizeObserver(() => {
      const was = height
      height = el.clientHeight
      if (isMobile() && was > 0 && height > 0) el.scrollTop += was - height
    })
    ro.observe(el)
    return () => ro.disconnect()
  }, [])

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
          setPosts((ps) => withReplies([...ps, ...l.posts.filter((p) => !ps.some((q) => q.id === p.id))], ps.length))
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

  // Load earlier posts until `seq` is among them, or the newest up to it, then show it.
  const jump = useCallback(
    async (id: string, seq: number) => {
      if (reveal(id)) return
      if (seq > last.current) {
        // Newer than what is shown: a phone asleep heard nothing of it. Shown once it is here.
        toReveal.current = id
        await catchUp(seq)
        return
      }
      try {
        let shown = postsRef.current
        let more: PostT[] = []
        let first = shown.length ? shown[0].seq : last.current + 1
        while (first > seq) {
          const l = await api.newest(channel, first, Math.max(PAGE, Math.min(200, first - seq + 10)))
          if (l.posts.length === 0) break
          more = [...l.posts, ...more]
          first = l.posts[0].seq
          if (first <= 1) break
        }
        if (more.length) {
          pinned.current = false
          toReveal.current = id
          setEarliest(first <= 1)
          setPosts((ps) => [...more.filter((p) => !ps.some((q) => q.id === p.id)), ...ps])
        } else reveal(id)
      } catch (e) {
        onError((e as ApiError).message)
      }
    },
    [channel, onError, reveal, catchUp],
  )

  // A post to show as the channel opens: taken once it has loaded.
  useEffect(() => {
    if (loaded && jumpTo) {
      onJumped?.()
      jump(jumpTo.id, jumpTo.seq)
    }
  }, [loaded, jumpTo, onJumped, jump])

  const update = useCallback((p: PostT) => setPosts((ps) => ps.map((q) => (q.id === p.id ? p : q))), [])

  useImperativeHandle(ref, () => ({ catchUp, reload, reveal, jump, update }), [catchUp, reload, reveal, jump, update])

  // Keep the newest post in view while following; keep the reading position after loading
  // earlier posts.
  useLayoutEffect(() => {
    const el = box.current
    if (!el) return
    if (toReveal.current && reveal(toReveal.current)) {
      toReveal.current = null
    } else if (restore.current !== null) {
      el.scrollTop = el.scrollHeight - restore.current
      restore.current = null
    } else if (pinned.current) {
      el.scrollTop = el.scrollHeight
    }
  }, [posts, reveal])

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

/** Posts from `from` on that reply to posts shown: one more reply each (a new reply arrived). */
function withReplies(ps: PostT[], from: number): PostT[] {
  const add = new Map<string, number>()
  for (const p of ps.slice(from)) if (p.reply_to) add.set(p.reply_to, (add.get(p.reply_to) ?? 0) + 1)
  if (!add.size) return ps
  // Posts that came with the new ones already count them.
  return ps.map((p, i) => (i < from && add.has(p.id) ? { ...p, replies: (p.replies ?? 0) + add.get(p.id)! } : p))
}
