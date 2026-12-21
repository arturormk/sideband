// The signed-in layout: channels and people, the stream with the composer (or the recent posts
// of every channel, or a search of the vault), and a side pane in tabs: the scratchpad, about the channel, its wiki,
// and whatever was opened last.
import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties, type DragEvent, type KeyboardEvent, type PointerEvent, type ReactNode } from 'react'
import { api, ApiError, encodePath, wikiPageOf, type Channel, type ChannelLayout, type Doc, type FlagList, type Me, type Kind, type Maps, type Participant, type Post as PostT, type ReadMarks } from './api'
import { Documents } from './Documents'
import { FlagsView } from './Flags'
import { DocumentView } from './DocumentView'
import { ChannelAbout, NewChannel } from './Channels'
import { ChannelTree, OwnPlace, type Naming } from './ChannelTree'
import { EMPTY, byName, folderOf, shownName } from './layout'
import { Composer } from './Composer'
import { MovePost } from './MovePost'
import { RemoveAttachments } from './RemoveAttachments'
import { DeletePost } from './DeletePost'
import { plural, t, type Settings } from './i18n'
import { SettingsForm } from './Settings'
import { useLiveEvents, type LiveEvent } from './events'
import { SignOut } from './Gate'
import { IconButton, type IconName } from './Icons'
import { Author } from './Post'
import { FileView, NoteView, PostView, ProfileView, VersionsView, type ItemView, type PaneView } from './Pane'
import { PaneStrip, PaneTabs, panelId, tabId, type Tab, type TabKey } from './PaneTabs'
import { PostEditor } from './PostEditor'
import { Recent, type RecentHandle } from './Recent'
import { channelUrl, go, searchUrl, type Route } from './route'
import { Search, type SearchActions } from './Search'
import { Scratchpads } from './Scratchpad'
import { Stream, type StreamHandle } from './Stream'
import { ConversationView } from './Conversation'
import { HOME, Wiki } from './Wiki'

const documentsUrl = (name: string) => `${channelUrl(name)}/documents`

// The widths of the rail and of the side pane, in pixels, dragged by their inner edges and
// kept on this device.
type Bounds = { key: string; initial: number; min: number; max: number }
const RAIL: Bounds = { key: 'sideband.rail-width', initial: 216, min: 160, max: 480 }
const PANE: Bounds = { key: 'sideband.pane-width', initial: 432, min: 320, max: 960 }
// Room the stream keeps when the pane is widened.
const STREAM_MIN = 384
const clampTo = (b: Bounds, w: number) => Math.round(Math.min(b.max, Math.max(b.min, w)))

/** Both sets of read marks, each channel at the further one: marks only move forward. */
function furthest(a: ReadMarks, b: ReadMarks): ReadMarks {
  const out = { ...a }
  for (const [c, n] of Object.entries(b)) if (n > (out[c] ?? 0)) out[c] = n
  return out
}

function useStoredWidth(b: Bounds) {
  const [width, setWidth] = useState(() => {
    const w = Number(localStorage.getItem(b.key))
    return w ? clampTo(b, w) : b.initial
  })
  const set = useCallback(
    (w: number) => {
      const c = clampTo(b, w)
      setWidth(c)
      if (c === b.initial) localStorage.removeItem(b.key)
      else localStorage.setItem(b.key, String(c))
    },
    [b],
  )
  return [width, set] as const
}

/** An edge between columns: drag it, or focus it and use the arrow keys; a double click resets.
 * `side` is where the column it sizes lies: the rail is left of its edge, the pane right. */
function Resize({
  bounds,
  side,
  width,
  max = bounds.max,
  onWidth,
  className,
  label,
}: {
  bounds: Bounds
  side: 'left' | 'right'
  width: number
  max?: number
  onWidth: (w: number) => void
  className: string
  label: string
}) {
  const start = useRef<{ x: number; w: number } | null>(null)
  const sign = side === 'left' ? 1 : -1
  const set = (w: number) => onWidth(Math.min(w, Math.max(bounds.min, max)))
  const down = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return
    e.preventDefault()
    e.currentTarget.setPointerCapture(e.pointerId)
    start.current = { x: e.clientX, w: width }
    e.currentTarget.classList.add('dragging')
    document.body.classList.add('resizing')
  }
  const move = (e: PointerEvent<HTMLDivElement>) => {
    if (start.current) set(start.current.w + sign * (e.clientX - start.current.x))
  }
  const up = (e: PointerEvent<HTMLDivElement>) => {
    start.current = null
    e.currentTarget.classList.remove('dragging')
    document.body.classList.remove('resizing')
  }
  const key = (e: KeyboardEvent<HTMLDivElement>) => {
    const step = e.shiftKey ? 64 : 16
    if (e.key === 'ArrowLeft') set(width - sign * step)
    else if (e.key === 'ArrowRight') set(width + sign * step)
    else if (e.key === 'Home') set(bounds.min)
    else if (e.key === 'End') set(bounds.max)
    else return
    e.preventDefault()
  }
  return (
    <div
      className={`resize ${className}`}
      role="separator"
      aria-orientation="vertical"
      aria-label={label}
      aria-valuemin={bounds.min}
      aria-valuemax={bounds.max}
      aria-valuenow={width}
      tabIndex={0}
      onPointerDown={down}
      onPointerMove={move}
      onPointerUp={up}
      onPointerCancel={up}
      onKeyDown={key}
      onDoubleClick={() => onWidth(bounds.initial)}
    />
  )
}

export function Workspace({
  me,
  route,
  settings,
  onSettings,
  onMeChanged,
}: {
  me: Me & { handle: string }
  route: Route
  settings: Settings
  onSettings: (s: Settings) => Promise<void>
  onMeChanged: () => void
}) {
  const [channels, setChannels] = useState<Channel[]>([])
  const [maps, setMaps] = useState<Maps | null>(null)
  // Finding channels by their words and properties (D23); `found` is null when not looking.
  const [find, setFind] = useState<{ q: string; prop: [string, string] | null }>({ q: '', prop: null })
  const [found, setFound] = useState<Set<string> | null>(null)
  const [people, setPeople] = useState<Participant[]>([])
  const [problem, setProblem] = useState<string | null>(null)
  // The tab chosen, and what the third tab holds (whatever was opened last).
  const [tab, setTab] = useState<TabKey>('scratchpad')
  const [item, setItem] = useState<ItemView | null>(null)
  const [paneOpen, setPaneOpen] = useState(() => matchMedia('(min-width: 1100px)').matches)
  const [padVersion, setPadVersion] = useState(0)
  const [allPadsVersion, setAllPadsVersion] = useState(0)
  // The wiki page shown, for the channel it belongs to (another channel opens at Home), and
  // a count of changes to the channel's wiki (D26).
  const [wikiAt, setWikiAt] = useState<{ channel: string; page: string } | null>(null)
  const [wikiVersion, setWikiVersion] = useState(0)
  const [replyTo, setReplyTo] = useState<PostT | null>(null)
  const [lastChannel, setLastChannel] = useState<string | null>(null)
  const [external, setExternal] = useState<string | null>(null)
  const [railWidth, setRailWidth] = useStoredWidth(RAIL)
  const [paneWidth, setPaneWidth] = useStoredWidth(PANE)
  const [editing, setEditing] = useState<PostT | null>(null)
  const [edits, setEdits] = useState(0) // posts edited: views of one post load it again
  const [docsVersion, setDocsVersion] = useState(0) // posts changed: documents load again
  const [replacing, setReplacing] = useState<Doc | null>(null) // a new version being posted (D22)
  const stream = useRef<StreamHandle>(null)
  // A post chosen in a conversation, to show once its channel's stream is there.
  const [jumpTo, setJumpTo] = useState<{ channel: string; id: string; seq: number } | null>(null)
  const recent = useRef<RecentHandle>(null)

  // How far you have read each channel (D27). A channel whose last post is past its mark shows
  // a dot: something new, nothing owed. Marks go to the server a moment later, a few at once.
  const [reads, setReads] = useState<ReadMarks>({})
  const unsent = useRef<ReadMarks>({})
  const sendTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const takeReads = useCallback((got: ReadMarks) => setReads((r) => furthest(r, got)), [])
  const markRead = useCallback(
    (marks: ReadMarks) => {
      takeReads(marks)
      unsent.current = furthest(unsent.current, marks)
      clearTimeout(sendTimer.current)
      sendTimer.current = setTimeout(() => {
        const send = unsent.current
        unsent.current = {}
        if (Object.keys(send).length)
          api
            .markRead(send)
            .then((r) => takeReads(r.read))
            // Shown read here regardless; the next list of channels says what was kept.
            .catch(() => {})
      }, 500)
    },
    [takeReads],
  )
  useEffect(() => () => clearTimeout(sendTimer.current), [])

  // Flags (D32): everyone's, with their posts, for the Flagged tab and for saying who flagged a
  // post. Loaded again a moment after someone's flags change (here, elsewhere, or in the
  // vault), a few changes at once.
  const [flagLists, setFlagLists] = useState<FlagList[] | null>(null)
  const flagTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined)
  const loadFlags = useCallback((soon = false) => {
    clearTimeout(flagTimer.current)
    const run = () =>
      api
        .flags('full')
        .then((r) => setFlagLists(r.participants))
        .catch(() => {})
    if (soon) flagTimer.current = setTimeout(run, 300)
    else run()
  }, [])
  useEffect(() => {
    loadFlags()
    return () => clearTimeout(flagTimer.current)
  }, [loadFlags])
  const myFlags = flagLists?.find((l) => l.handle === me.handle)?.posts.length ?? 0
  const flagMap = useMemo(() => {
    const m = new Map<string, string[]>()
    for (const l of flagLists ?? []) for (const p of l.posts) m.set(p.id, [...(m.get(p.id) ?? []), l.handle])
    return m
  }, [flagLists])

  // Your own folders and names for channels (D24), as last saved; changes show at once and are
  // saved one after another, each against the one before.
  const [layout, setLayout] = useState<ChannelLayout>(me.channel_layout ?? EMPTY)
  const savedLayout = useRef<ChannelLayout>(me.channel_layout ?? EMPTY)
  const saving = useRef<Promise<boolean>>(Promise.resolve(true))
  const [naming, setNaming] = useState<Naming | null>(null)
  useEffect(() => {
    // Changed in another tab, or in the vault.
    const l = me.channel_layout ?? EMPTY
    savedLayout.current = l
    setLayout(l)
  }, [me.channel_layout])
  const saveLayout = useCallback((l: ChannelLayout): Promise<boolean> => {
    setLayout(l)
    const run = async () => {
      try {
        const saved = await api.saveLayout(l, savedLayout.current)
        savedLayout.current = saved
        setLayout(saved)
        return true
      } catch (err) {
        const x = err as ApiError
        if (x.kind === 'layout_changed' && x.extra.current) {
          savedLayout.current = x.extra.current as ChannelLayout
          setProblem(t('Your folders were changed elsewhere (in another tab, or in the vault): here they are as they are now. Make your change again.'))
        } else setProblem(x.message)
        setLayout(savedLayout.current)
        return false
      }
    }
    const next = saving.current.then(run)
    saving.current = next
    return next
  }, [])
  const label = useCallback((name: string) => shownName(layout, name), [layout])

  const listed = found ? channels.filter((c) => found.has(c.name)) : channels
  const active = listed.filter((c) => !c.archived)
  const archived = listed.filter((c) => c.archived)
  const onRecent = route.page === 'recent'
  const onSearch = route.page === 'search'
  const onDocuments = route.page === 'channel' && route.documents
  const firstActive = active[0]?.name
  const byLabel = (a: Channel, b: Channel) => byName(label(a.name), label(b.name))
  const channel =
    route.page === 'channel' ? route.channel : onRecent || onSearch ? null : (lastChannel ?? firstActive ?? null)

  const loadChannels = useCallback(() => {
    api
      .channels()
      .then((r) => {
        setChannels(r.channels)
        setMaps(r.maps)
        takeReads(r.read)
      })
      .catch((e: ApiError) => setProblem(e.message))
  }, [takeReads])
  const isNew = useCallback((c: Channel) => c.last_seq > (reads[c.name] ?? 0), [reads])
  const newNames = useMemo(() => new Set(channels.filter(isNew).map((c) => c.name)), [channels, isNew])

  const looking = find.q.trim() !== '' || find.prop !== null
  useEffect(() => {
    if (!looking) {
      setFound(null)
      return
    }
    let gone = false
    const timer = setTimeout(() => {
      api
        .channels({ q: find.q, props: find.prop ? [find.prop] : [] })
        .then((r) => {
          if (gone) return
          const names = new Set(r.channels.map((c) => c.name))
          // The names you give channels find them too (D24).
          const q = find.q.trim().toLowerCase()
          if (q && !find.prop)
            for (const [ch, e] of Object.entries(layout.channels)) if (e.name?.toLowerCase().includes(q)) names.add(ch)
          setFound(names)
        })
        .catch((e: ApiError) => !gone && setProblem(e.message))
    }, 200)
    return () => {
      gone = true
      clearTimeout(timer)
    }
    // Again when channels change: a new property value may now match.
  }, [looking, find, channels, layout])

  useEffect(() => {
    loadChannels()
    api.participants().then((r) => setPeople(r.participants)).catch((e: ApiError) => setProblem(e.message))
  }, [loadChannels])

  useEffect(() => {
    if (route.page === 'channel') setLastChannel(route.channel)
    if (route.page === 'vault') {
      // A wiki page opens in its channel's wiki; any other note in the third tab.
      const w = wikiPageOf(route.path)
      if (w) {
        setWikiAt(w)
        setLastChannel(w.channel)
        setTab('wiki')
      } else {
        setItem({ kind: 'note', path: route.path })
        setTab('item')
      }
      setPaneOpen(true)
    }
    if (route.page === 'home' && firstActive) go(channelUrl(firstActive), true)
  }, [route, firstActive])

  // A reply started in Recent carries over to its channel; anything else starts afresh.
  useEffect(() => setReplyTo((r) => (r && r.channel === channel ? r : null)), [channel])
  useEffect(() => setReplacing((d) => (d && d.channel === channel ? d : null)), [channel])

  const kinds = useMemo(() => new Map<string, Kind>(people.map((p) => [p.handle, p.kind])), [people])

  const show = useCallback((v: PaneView) => {
    if (v.kind === 'scratchpad' || v.kind === 'channel' || v.kind === 'wiki') setTab(v.kind)
    else {
      setItem(v)
      setTab('item')
    }
    setPaneOpen(true)
  }, [])
  const open = useMemo(
    () => ({
      note: (path: string) => {
        const w = wikiPageOf(path)
        if (w) {
          // In its channel's wiki tab.
          setWikiAt(w)
          show({ kind: 'wiki' })
          go(channelUrl(w.channel))
          return
        }
        show({ kind: 'note', path })
        history.pushState(null, '', `/vault/${encodePath(path)}`)
      },
      file: (url: string, name: string) => show({ kind: 'file', url, name }),
      profile: (handle: string) => show({ kind: 'profile', handle }),
      document: (path: string) => show({ kind: 'document', path }),
      post: (id: string) => {
        if (!(stream.current?.reveal(id) || recent.current?.reveal(id))) show({ kind: 'post', id })
      },
    }),
    [show],
  )
  const reportError = useCallback((m: string) => setProblem(m), [])
  const updateChannel = useCallback((c: Channel) => {
    setChannels((cs) => (cs.some((x) => x.name === c.name) ? cs.map((x) => (x.name === c.name ? c : x)) : [...cs, c]))
  }, [])

  useLiveEvents((e: LiveEvent) => {
    if (['ready', 'post', 'edited', 'deleted', 'attachment_removed', 'moved', 'lagged'].includes(e.type))
      setDocsVersion((n) => n + 1)
    switch (e.type) {
      case 'ready':
        if (channel && e.last_seq[channel]) stream.current?.catchUp(e.last_seq[channel])
        recent.current?.refresh()
        loadChannels()
        break
      case 'post': {
        if (e.channel === channel) stream.current?.catchUp(e.seq)
        recent.current?.refresh()
        // Your own post is nothing new to you, if you had read all before it (as the server).
        const was = channels.find((c) => c.name === e.channel)
        if (e.author === me.handle && was && (reads[e.channel] ?? 0) >= was.last_seq) takeReads({ [e.channel]: e.seq })
        setChannels((cs) =>
          cs.map((c) =>
            c.name === e.channel && e.seq > c.last_seq ? { ...c, last_seq: e.seq, posts: c.posts + 1 } : c,
          ),
        )
        break
      }
      case 'edited':
      case 'deleted':
      case 'attachment_removed':
        if (flagMap.has(e.id)) loadFlags(true)
        api
          .post(e.id)
          .then(showEdited)
          .catch(() => {})
        break
      case 'scratchpad':
        if (e.channel === channel) setPadVersion((v) => v + 1)
        setAllPadsVersion((v) => v + 1)
        break
      case 'flags':
        loadFlags(true)
        break
      case 'participant':
        api.participants().then((r) => setPeople(r.participants)).catch(() => {})
        // Your settings changed in another tab, or in the vault.
        if (e.handle === me.handle) onMeChanged()
        break
      case 'channel':
        loadChannels()
        break
      case 'wiki':
        if (e.channel === channel) {
          setWikiVersion((v) => v + 1)
          // The page shown was retitled: follow it.
          if (e.action === 'retitled' && e.to)
            setWikiAt((w) => (w && w.channel === e.channel && w.page === e.page ? { channel: e.channel, page: e.to! } : w))
        }
        break
      case 'moved':
        if (e.ids.some((id) => flagMap.has(id))) loadFlags(true)
        // The old places now hold notes; the new ones come as post events.
        if (e.channel === channel || e.to === channel) stream.current?.reload()
        recent.current?.refresh()
        loadChannels()
        break
      case 'lagged':
        if (channel) stream.current?.catchUp(Number.MAX_SAFE_INTEGER)
        recent.current?.refresh()
        setPadVersion((v) => v + 1)
        setAllPadsVersion((v) => v + 1)
        setWikiVersion((v) => v + 1)
        loadChannels()
        break
      case 'external':
        if (e.action === 'flagged')
          setExternal(t('{path} was changed outside Sideband ({kind}). Posts are history: the stream keeps what was published.', { path: e.path, kind: e.kind }))
        break
    }
  })

  // An edited post, wherever it is shown.
  function showEdited(p: PostT) {
    stream.current?.update(p)
    recent.current?.update(p)
    setEdits((n) => n + 1)
    setItem((v) => {
      if (!v) return v
      if ((v.kind === 'versions' || v.kind === 'remove' || v.kind === 'delete') && v.post.id === p.id) return { ...v, post: p }
      // A deleted attachment (D19), or an earlier version deleted for good with its post (D20),
      // that is open here: show its post instead.
      const version = (path: string) => /(^|\/)Versions\//.test(path)
      const gone =
        (v.kind === 'file' && v.url.includes(`/${p.id}/`) && !p.attachments.some((a) => a.url === v.url)) ||
        (v.kind === 'note' &&
          v.path.includes(`/${p.id}/`) &&
          !p.attachments.some((a) => a.path === v.path) &&
          (!version(v.path) || !!p.erased))
      return gone ? { kind: 'post', id: p.id } : v
    })
  }

  const ctx = {
    me: me.handle,
    kinds,
    open,
    reply: (p: PostT) => {
      setReplyTo(p)
      if (p.channel !== channel) go(channelUrl(p.channel))
    },
    move: (p: PostT) => show({ kind: 'move', post: p }),
    removeAttachments: (p: PostT) => show({ kind: 'remove', post: p }),
    delete: (p: PostT) => show({ kind: 'delete', post: p }),
    // The newest copy, with the revision the edit is made against.
    edit: (p: PostT) => {
      if (channels.find((c) => c.name === p.channel)?.archived)
        return setProblem(t('This channel is archived: its posts stay readable, and nothing new can be written in it.'))
      api
        .post(p.id)
        .then(setEditing)
        .catch((e: ApiError) => setProblem(e.message))
    },
    versions: (p: PostT) => show({ kind: 'versions', post: p }),
    conversation: (p: PostT) => show({ kind: 'conversation', id: p.id }),
    flaggedBy: (p: PostT) => (flagLists ? (flagMap.get(p.id) ?? []) : (p.flagged_by ?? [])),
    // Shown at once; the server's list follows (its participant event loads it again).
    flag: (p: PostT, flagged: boolean) => {
      setFlagLists((ls) => {
        if (!ls) return ls
        const own = ls.find((l) => l.handle === me.handle) ?? { handle: me.handle, kind: me.kind, posts: [] }
        const posts = own.posts.filter((x) => x.id !== p.id)
        const next = { ...own, posts: flagged ? [p, ...posts] : posts }
        return ls.some((l) => l.handle === me.handle) ? ls.map((l) => (l.handle === me.handle ? next : l)) : [...ls, next]
      })
      api.flag(p.id, flagged).catch((e: ApiError) => {
        setProblem(e.message)
        loadFlags()
      })
    },
  }
  const recentCtx = { ...ctx, openChannel: (name: string) => go(channelUrl(name)) }
  // A search result opens where it lives: a post or document in the pane, an entry or a
  // channel's description in its channel.
  const searchActions: SearchActions = {
    openPost: (id) => show({ kind: 'post', id }),
    openDocument: (id) => show({ kind: 'document', path: id }),
    openScratchpad: (ch) => {
      go(channelUrl(ch))
      show({ kind: 'scratchpad' })
    },
    openChannel: (ch) => {
      go(channelUrl(ch))
      show({ kind: 'channel' })
    },
    openWiki: (ch, page) => {
      setWikiAt({ channel: ch, page })
      go(channelUrl(ch))
      show({ kind: 'wiki' })
    },
    openProfile: (handle) => show({ kind: 'profile', handle }),
  }
  const isOpen = (name: string) => !!channels.find((c) => c.name === name && !c.archived)
  // "Upload new version": the composer of the document's channel carries it (D22).
  const replace = (d: Doc) => {
    setReplacing(d)
    if (d.channel !== channel) go(onDocuments ? documentsUrl(d.channel) : channelUrl(d.channel))
  }
  const replacingStale = () => {
    if (!replacing) return
    api
      .document(replacing.id)
      .then((d) => {
        setReplacing(d)
        show({ kind: 'document', path: d.id })
      })
      .catch((e: ApiError) => setProblem(e.message))
  }
  const current = channels.find((c) => c.name === channel)
  // A post chosen in a conversation: shown in its channel's stream, loaded as far back as needed.
  const jump = (p: PostT) => {
    if (p.channel === channel && !onDocuments && stream.current) stream.current.jump(p.id, p.seq)
    else {
      setJumpTo({ channel: p.channel, id: p.id, seq: p.seq })
      go(channelUrl(p.channel))
    }
  }

  // The pane's tabs: the channel's three when there is a channel, and one more when something
  // was opened. The tab shown is the one chosen, when it is there.
  const tabs: Tab[] = [
    ...(channel
      ? [
          { key: 'scratchpad' as const, label: t('Scratchpad'), icon: 'scratchpad' as const },
          { key: 'channel' as const, label: t('Channel'), icon: 'info' as const },
          { key: 'wiki' as const, label: t('Wiki'), icon: 'wiki' as const },
        ]
      : []),
    ...(item ? [{ key: 'item' as const, label: paneTitle(item), icon: paneIcon(item) }] : []),
  ]
  const shownTab: TabKey | null = tabs.some((x) => x.key === tab) ? tab : (tabs[0]?.key ?? null)
  const itemShown = (kind: ItemView['kind']) => paneOpen && shownTab === 'item' && item?.kind === kind
  // Panels stay as they are (an entry being edited, a scroll position) while another tab is
  // shown: each is kept once it has been shown, until the pane closes.
  const [kept, setKept] = useState<Set<TabKey>>(new Set())
  useEffect(() => {
    if (!paneOpen) {
      if (kept.size) setKept(new Set())
    }
    else if (shownTab && !kept.has(shownTab)) setKept(new Set(kept).add(shownTab))
  }, [paneOpen, shownTab, kept])
  const keep = (k: TabKey) => k === shownTab || kept.has(k)
  const leaveVault = () => {
    if (route.page === 'vault') go(channel ? channelUrl(channel) : '/recent')
  }
  const closeItem = () => {
    setItem(null)
    if (tab === 'item') setTab('scratchpad')
    leaveVault()
  }

  const channelLink = (c: Channel, drag?: (e: DragEvent) => void) => (
    <li key={c.name}>
      <a
        href={channelUrl(c.name)}
        draggable={!!drag}
        onDragStart={drag}
        title={label(c.name) !== c.name ? c.name : undefined}
        aria-current={c.name === channel ? 'page' : undefined}
        className={newNames.has(c.name) ? 'new' : undefined}
        onClick={(e) => {
          e.preventDefault()
          go(channelUrl(c.name))
        }}
      >
        <span className="name">{label(c.name)}</span>
        {newNames.has(c.name) && <span className="new-dot" role="img" aria-label={t('New posts')} title={t('New posts')} />}
        {c.posts > 0 && (
          <span className="count" title={t(c.posts === 1 ? '{n} post' : '{n} posts', { n: c.posts })}>
            {c.posts}
          </span>
        )}
      </a>
    </li>
  )

  return (
    <div
      className={`workspace${paneOpen && shownTab ? ' with-pane' : shownTab ? ' with-strip' : ''}`}
      style={{ '--rail-width': `${railWidth}px`, '--pane-width': `${paneWidth}px` } as CSSProperties}
    >
      <nav className="rail" aria-label={t('Channels and people')}>
        <div className="rail-scroll">
          <p className="wordmark">Sideband</p>
          <ul>
            <li>
              <a
                href="/recent"
                className="recent-link"
                aria-current={onRecent ? 'page' : undefined}
                onClick={(e) => {
                  e.preventDefault()
                  go('/recent')
                }}
              >
                {t('Recent')}
              </a>
              {newNames.size > 0 && (
                // The channels with a dot, gathered under Recent: where something new is (D27).
                <ul className="new-channels" aria-label={t('Channels with new posts')}>
                  {channels
                    .filter((c) => newNames.has(c.name))
                    .sort(byLabel)
                    .map((c) => (
                      <li key={c.name}>
                        <a
                          href={channelUrl(c.name)}
                          title={label(c.name) !== c.name ? c.name : undefined}
                          aria-current={c.name === channel ? 'page' : undefined}
                          className="new"
                          onClick={(e) => {
                            e.preventDefault()
                            go(channelUrl(c.name))
                          }}
                        >
                          <span className="name">{label(c.name)}</span>
                          <span className="new-dot" role="img" aria-label={t('New posts')} title={t('New posts')} />
                        </a>
                      </li>
                    ))}
                </ul>
              )}
            </li>
            <li>
              <a
                href="/search"
                className="recent-link"
                aria-current={onSearch ? 'page' : undefined}
                onClick={(e) => {
                  e.preventDefault()
                  go(searchUrl(onSearch ? route.q : ''))
                }}
              >
                {t('Search')}
              </a>
            </li>
            <li>
              <a
                href="#flagged"
                className="recent-link"
                aria-current={itemShown('flags') ? 'page' : undefined}
                onClick={(e) => {
                  e.preventDefault()
                  show({ kind: 'flags' })
                }}
              >
                <span className="name">{t('Flagged')}</span>
                {myFlags > 0 && (
                  <span className="count" title={plural(myFlags, '{n} post flagged by you', '{n} posts flagged by you')}>
                    {myFlags}
                  </span>
                )}
              </a>
            </li>
          </ul>
          <div className="rail-head">
            <h2>{t('Channels')}</h2>
            {newNames.size > 0 && (
              <button
                className="quiet add"
                aria-label={t('Mark every channel read')}
                title={t('Mark every channel read')}
                onClick={() => markRead(Object.fromEntries(channels.filter(isNew).map((c) => [c.name, c.last_seq])))}
              >
                <span aria-hidden="true">✓</span>
              </button>
            )}
            <button
              className="quiet add"
              aria-label={t('New folder (only you see it)')}
              title={t('New folder (only you see it)')}
              onClick={() => setNaming({ kind: 'new', parent: '' })}
            >
              <span aria-hidden="true">⊞</span>
            </button>
            <button
              className="quiet add"
              aria-label={t('New channel')}
              title={t('New channel')}
              aria-pressed={itemShown('new-channel')}
              onClick={() => show({ kind: 'new-channel' })}
            >
              +
            </button>
          </div>
          <div className="channel-find" role="search">
            <input
              type="search"
              value={find.q}
              onChange={(e) => setFind({ ...find, q: e.target.value })}
              placeholder={t('Find channels')}
              aria-label={t('Find channels by name, topic, description or properties')}
            />
            {find.prop && (
              <span className="chip">
                {find.prop[0]}: {find.prop[1]}
                <button
                  className="quiet"
                  aria-label={t('Stop finding by {key}', { key: find.prop[0] })}
                  onClick={() => setFind({ ...find, prop: null })}
                >
                  ×
                </button>
              </span>
            )}
          </div>
          {found && listed.length === 0 && <p className="hint rail-none">{t('No channel matches.')}</p>}
          {found ? (
            <ul>{[...active].sort(byLabel).map((c) => channelLink(c))}</ul>
          ) : (
            <ChannelTree
              layout={layout}
              channels={active.map((c) => c.name)}
              naming={naming}
              setNaming={setNaming}
              isNew={(name) => newNames.has(name)}
              onLayout={(l) => void saveLayout(l)}
              channelLink={(name, _label, drag) => {
                const c = channels.find((x) => x.name === name)
                return c ? channelLink(c, drag) : null
              }}
            />
          )}
          {archived.length > 0 && (
            <details className="archived" open={!!current?.archived || undefined}>
              <summary>{t('Archived ({n})', { n: archived.length })}</summary>
              <ul>{[...archived].sort(byLabel).map((c) => channelLink(c))}</ul>
            </details>
          )}
          <h2>{t('People and agents')}</h2>
          <ul className="people">
            {people.map((p) => (
              <li key={p.handle}>
                <Author handle={p.handle} kind={p.kind} onOpen={() => show({ kind: 'profile', handle: p.handle })} />
              </li>
            ))}
          </ul>
        </div>
        <div className="me">
          <Author handle={me.handle} kind={me.kind} onOpen={() => show({ kind: 'profile', handle: me.handle })} />
          <span className="me-actions">
            <IconButton
              icon="settings"
              label={t('Settings')}
              aria-pressed={itemShown('settings')}
              onClick={() => (itemShown('settings') ? setPaneOpen(false) : show({ kind: 'settings' }))}
            />
            <SignOut icon />
          </span>
        </div>
        <Resize
          bounds={RAIL}
          side="left"
          width={railWidth}
          onWidth={setRailWidth}
          className="rail-resize"
          label={t('Width of the side bar')}
        />
      </nav>

      <main
        className="channel"
        aria-label={onRecent ? t('Recent posts') : onSearch ? t('Search') : (channel ?? t('Channel'))}
      >
        <header className="channel-head">
          {onSearch ? (
            <>
              <h1>{t('Search')}</h1>
              <p className="topic">{t('Posts, scratchpads, channels and documents of every channel.')}</p>
            </>
          ) : onRecent ? (
            <>
              <h1>{t('Recent')}</h1>
              <p className="topic">{t('The newest posts of every channel, newest first.')}</p>
            </>
          ) : (
            <>
              <h1 className="channel-name">{channel ? label(channel) : ''}</h1>
              {channel && label(channel) !== channel && (
                <span className="real-name" title={t('Everyone else, and every agent, knows it by this name.')}>
                  {channel}
                </span>
              )}
              {current?.archived && <span className="badge">{t('archived')}</span>}
              {current?.topic && <p className="topic">{current.topic}</p>}
              {channel && (
                <nav className="channel-tabs" aria-label={t('Views of the channel')}>
                  <a
                    href={channelUrl(channel)}
                    aria-current={!onDocuments ? 'page' : undefined}
                    onClick={(e) => {
                      e.preventDefault()
                      go(channelUrl(channel))
                    }}
                  >
                    {t('Posts')}
                  </a>
                  <a
                    href={documentsUrl(channel)}
                    aria-current={onDocuments ? 'page' : undefined}
                    onClick={(e) => {
                      e.preventDefault()
                      go(documentsUrl(channel))
                    }}
                  >
                    {t('Documents')}
                  </a>
                </nav>
              )}
            </>
          )}
        </header>
        {(problem || external) && (
          <div className="notice" role="status">
            <p>{problem ?? external}</p>
            <button
              className="quiet"
              onClick={() => {
                setProblem(null)
                setExternal(null)
              }}
            >
              {t('Dismiss')}
            </button>
          </div>
        )}
        {onRecent && <Recent ctx={recentCtx} ref={recent} onError={reportError} />}
        {route.page === 'search' && (
          <Search
            q={route.q}
            channel={route.channel}
            channels={[...channels].sort(byLabel).map((c) => c.name)}
            label={label}
            kinds={kinds}
            actions={searchActions}
          />
        )}
        {channel && (
          <>
            {onDocuments ? (
              <Documents
                key={`documents-${channel}`}
                channel={channel}
                kinds={kinds}
                version={docsVersion}
                openDocument={(d) => show({ kind: 'document', path: d.id })}
                openChannel={(name) => go(documentsUrl(name))}
              />
            ) : (
              <Stream
                key={`stream-${channel}`}
                channel={channel}
                ctx={ctx}
                ref={stream}
                onError={reportError}
                onRead={(seq) => markRead({ [channel]: seq })}
                jumpTo={jumpTo?.channel === channel ? jumpTo : null}
                onJumped={() => setJumpTo(null)}
              />
            )}
            {current?.archived ? (
              <div className="archived-note" role="status">
                <p>{t('This channel is archived: its posts stay readable, and nothing new can be written in it.')}</p>
                <button className="quiet" onClick={() => show({ kind: 'channel' })}>
                  {t('About this channel')}
                </button>
              </div>
            ) : (
              <Composer
                key={`composer-${channel}`}
                channel={channel}
                kinds={kinds}
                replyTo={replyTo}
                clearReply={() => setReplyTo(null)}
                open={open}
                onPublished={(seq) => stream.current?.catchUp(seq)}
                replacing={replacing && replacing.channel === channel ? replacing : null}
                clearReplacing={() => setReplacing(null)}
                onReplacingStale={replacingStale}
              />
            )}
          </>
        )}
        {editing && (
          <PostEditor
            key={editing.id}
            post={editing}
            kinds={kinds}
            open={open}
            onClose={() => setEditing(null)}
            onSaved={(p) => {
              setEditing(null)
              showEdited(p)
            }}
          />
        )}
      </main>

      {paneOpen && shownTab && (
        <aside className="pane" aria-label={t('Side pane')}>
          <Resize
            bounds={PANE}
            side="right"
            width={paneWidth}
            max={window.innerWidth - railWidth - STREAM_MIN}
            onWidth={setPaneWidth}
            className="pane-resize"
            label={t('Width of the side pane')}
          />
          <PaneTabs
            tabs={tabs}
            active={shownTab}
            onSelect={setTab}
            closeItem={item ? { label: t('Close this tab'), onClick: closeItem } : null}
            onClose={() => {
              setPaneOpen(false)
              leaveVault()
            }}
          />
          {channel && keep('scratchpad') && (
            <Panel tab="scratchpad" shown={shownTab}>
              <Scratchpads
                channel={channel}
                me={me.handle}
                kinds={kinds}
                version={padVersion}
                allVersion={allPadsVersion}
                label={label}
                openChannel={(ch) => go(channelUrl(ch))}
                open={open}
                openProfile={(h) => show({ kind: 'profile', handle: h })}
              />
            </Panel>
          )}
          {channel && keep('channel') && (
            <Panel tab="channel" shown={shownTab}>
              {current ? (
                <ChannelAbout
                  key={current.name}
                  channel={current}
                  peers={channels.filter((c) => folderOf(layout, c.name) === folderOf(layout, current.name))}
                  own={<OwnPlace key={`${current.name}:${layout.channels[current.name]?.name ?? ''}`} channel={current.name} layout={layout} onLayout={saveLayout} />}
                  maps={maps}
                  onFind={(key, value) => setFind({ q: '', prop: [key, value] })}
                  kinds={kinds}
                  open={open}
                  openProfile={(h) => show({ kind: 'profile', handle: h })}
                  onChanged={updateChannel}
                />
              ) : (
                <p className="hint">{t('This channel isn’t in the vault (any more).')}</p>
              )}
            </Panel>
          )}
          {channel && keep('wiki') && (
            <Panel tab="wiki" shown={shownTab}>
              <Wiki
                key={channel}
                channel={channel}
                archived={!!current?.archived}
                page={wikiAt?.channel === channel ? wikiAt.page : HOME}
                onPage={(page) => setWikiAt({ channel, page })}
                version={wikiVersion}
                open={open}
              />
            </Panel>
          )}
          {item && keep('item') && (
            <Panel tab="item" shown={shownTab}>
              {item.kind === 'note' && <NoteView path={item.path} open={open} />}
              {item.kind === 'document' && (
                <DocumentView
                  path={item.path}
                  version={docsVersion}
                  open={open}
                  openPost={open.post}
                  canReplace={(d) => isOpen(d.channel)}
                  onReplace={replace}
                />
              )}
              {item.kind === 'file' && <FileView url={item.url} name={item.name} />}
              {item.kind === 'profile' && <ProfileView handle={item.handle} open={open} />}
              {item.kind === 'post' && <PostView key={`${item.id}-${edits}`} id={item.id} ctx={ctx} />}
              {item.kind === 'versions' && <VersionsView post={item.post} open={open} />}
              {item.kind === 'conversation' && (
                <ConversationView key={item.id} id={item.id} version={docsVersion} channel={onRecent ? null : channel} onJump={jump} />
              )}
              {item.kind === 'flags' && <FlagsView lists={flagLists} ctx={{ ...recentCtx, postById: () => undefined }} />}
              {item.kind === 'settings' && (
                <SettingsForm settings={settings} path={`Participants/${me.handle}.md`} onChange={onSettings} />
              )}
              {item.kind === 'move' && <MovePost key={item.post.id} post={item.post} channels={channels} label={label} />}
              {item.kind === 'remove' && <RemoveAttachments key={item.post.id} post={item.post} onRemoved={showEdited} />}
              {item.kind === 'delete' && <DeletePost key={item.post.id} post={item.post} onDeleted={showEdited} />}
              {item.kind === 'new-channel' && (
                <NewChannel
                  taken={channels.map((c) => c.name)}
                  onCreated={(c) => {
                    updateChannel(c)
                    setItem(null)
                    show({ kind: 'channel' })
                    go(channelUrl(c.name))
                  }}
                />
              )}
            </Panel>
          )}
        </aside>
      )}
      {!paneOpen && shownTab && (
        <PaneStrip
          tabs={tabs}
          onOpen={(k) => {
            setTab(k)
            setPaneOpen(true)
          }}
        />
      )}
    </div>
  )
}

/** One tab's panel; the others are kept, hidden. */
function Panel({ tab, shown, children }: { tab: TabKey; shown: TabKey; children: ReactNode }) {
  return (
    <div className="pane-body" role="tabpanel" id={panelId(tab)} aria-labelledby={tabId(tab)} hidden={tab !== shown}>
      {children}
    </div>
  )
}

function paneIcon(v: ItemView): IconName {
  switch (v.kind) {
    case 'note':
    case 'document':
      return 'document'
    case 'file':
      return 'attachment'
    case 'profile':
      return 'person'
    case 'post':
      return 'post'
    case 'conversation':
      return 'conversation'
    case 'versions':
      return 'history'
    case 'move':
      return 'move'
    case 'remove':
    case 'delete':
      return 'trash'
    case 'new-channel':
      return 'plus'
    case 'settings':
      return 'settings'
    case 'flags':
      return 'flag'
  }
}

function paneTitle(v: ItemView): string {
  switch (v.kind) {
    case 'note':
    case 'document':
      return t('Document')
    case 'file':
      return t('Attachment')
    case 'profile':
      return t('Profile')
    case 'post':
      return t('Post')
    case 'conversation':
      return t('Conversation')
    case 'new-channel':
      return t('New channel')
    case 'move':
      return t('Move a post')
    case 'delete':
      return t('Delete a post')
    case 'remove':
      return t('Delete attachments')
    case 'versions':
      return t('Earlier versions')
    case 'settings':
      return t('Settings')
    case 'flags':
      return t('Flagged')
  }
}
