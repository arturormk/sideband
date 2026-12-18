// The signed-in layout: channels and people, the stream with the composer (or the recent posts
// of every channel), and a side pane for the scratchpad or whatever was opened.
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { api, ApiError, encodePath, type Channel, type Me, type Kind, type Participant, type Post as PostT } from './api'
import { ChannelAbout, NewChannel } from './Channels'
import { Composer } from './Composer'
import { MovePost } from './MovePost'
import { useLiveEvents, type LiveEvent } from './events'
import { SignOut } from './Gate'
import { Author } from './Post'
import { FileView, NoteView, PostView, ProfileView, type PaneView } from './Pane'
import { Recent, type RecentHandle } from './Recent'
import { go, type Route } from './route'
import { Scratchpads } from './Scratchpad'
import { Stream, type StreamHandle } from './Stream'

const channelUrl = (name: string) => `/c/${encodeURIComponent(name)}`

export function Workspace({ me, route }: { me: Me & { handle: string }; route: Route }) {
  const [channels, setChannels] = useState<Channel[]>([])
  const [people, setPeople] = useState<Participant[]>([])
  const [problem, setProblem] = useState<string | null>(null)
  const [pane, setPane] = useState<PaneView>({ kind: 'scratchpad' })
  const [paneOpen, setPaneOpen] = useState(() => matchMedia('(min-width: 1100px)').matches)
  const [padVersion, setPadVersion] = useState(0)
  const [replyTo, setReplyTo] = useState<PostT | null>(null)
  const [lastChannel, setLastChannel] = useState<string | null>(null)
  const [external, setExternal] = useState<string | null>(null)
  const stream = useRef<StreamHandle>(null)
  const recent = useRef<RecentHandle>(null)

  const active = channels.filter((c) => !c.archived)
  const archived = channels.filter((c) => c.archived)
  const onRecent = route.page === 'recent'
  const firstActive = active[0]?.name
  const channel =
    route.page === 'channel' ? route.channel : onRecent ? null : (lastChannel ?? firstActive ?? null)

  const loadChannels = useCallback(() => {
    api
      .channels()
      .then((r) => setChannels(r.channels))
      .catch((e: ApiError) => setProblem(e.message))
  }, [])

  useEffect(() => {
    loadChannels()
    api.participants().then((r) => setPeople(r.participants)).catch((e: ApiError) => setProblem(e.message))
  }, [loadChannels])

  useEffect(() => {
    if (route.page === 'channel') setLastChannel(route.channel)
    if (route.page === 'vault') {
      setPane({ kind: 'note', path: route.path })
      setPaneOpen(true)
    }
    if (route.page === 'home' && firstActive) go(channelUrl(firstActive), true)
  }, [route, firstActive])

  // A reply started in Recent carries over to its channel; anything else starts afresh.
  useEffect(() => setReplyTo((r) => (r && r.channel === channel ? r : null)), [channel])

  const kinds = useMemo(() => new Map<string, Kind>(people.map((p) => [p.handle, p.kind])), [people])

  const show = useCallback((v: PaneView) => {
    setPane(v)
    setPaneOpen(true)
  }, [])
  const open = useMemo(
    () => ({
      note: (path: string) => {
        show({ kind: 'note', path })
        history.pushState(null, '', `/vault/${encodePath(path)}`)
      },
      file: (url: string, name: string) => show({ kind: 'file', url, name }),
      profile: (handle: string) => show({ kind: 'profile', handle }),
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
    switch (e.type) {
      case 'ready':
        if (channel && e.last_seq[channel]) stream.current?.catchUp(e.last_seq[channel])
        recent.current?.refresh()
        loadChannels()
        break
      case 'post':
        if (e.channel === channel) stream.current?.catchUp(e.seq)
        recent.current?.refresh()
        setChannels((cs) => cs.map((c) => (c.name === e.channel ? { ...c, last_seq: Math.max(c.last_seq, e.seq) } : c)))
        break
      case 'scratchpad':
        if (e.channel === channel) setPadVersion((v) => v + 1)
        break
      case 'participant':
        api.participants().then((r) => setPeople(r.participants)).catch(() => {})
        break
      case 'channel':
        loadChannels()
        break
      case 'moved':
        // The old places now hold notes; the new ones come as post events.
        if (e.channel === channel || e.to === channel) stream.current?.reload()
        recent.current?.refresh()
        break
      case 'lagged':
        if (channel) stream.current?.catchUp(Number.MAX_SAFE_INTEGER)
        recent.current?.refresh()
        setPadVersion((v) => v + 1)
        loadChannels()
        break
      case 'external':
        if (e.action === 'flagged') setExternal(`${e.path} was ${e.kind} outside Sideband. Posts are history: the stream keeps what was published.`)
        break
    }
  })

  const ctx = {
    me: me.handle,
    kinds,
    open,
    reply: (p: PostT) => {
      setReplyTo(p)
      if (p.channel !== channel) go(channelUrl(p.channel))
    },
    move: (p: PostT) => show({ kind: 'move', post: p }),
  }
  const recentCtx = { ...ctx, openChannel: (name: string) => go(channelUrl(name)) }
  const current = channels.find((c) => c.name === channel)
  const shownChannel = pane.kind === 'channel' ? channels.find((c) => c.name === pane.name) : undefined

  const channelLink = (c: Channel) => (
    <li key={c.name}>
      <a
        href={channelUrl(c.name)}
        aria-current={c.name === channel ? 'page' : undefined}
        onClick={(e) => {
          e.preventDefault()
          go(channelUrl(c.name))
        }}
      >
        {c.name}
      </a>
    </li>
  )

  return (
    <div className={`workspace${paneOpen ? ' with-pane' : ''}`}>
      <nav className="rail" aria-label="Channels and people">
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
              Recent
            </a>
          </li>
        </ul>
        <div className="rail-head">
          <h2>Channels</h2>
          <button
            className="quiet add"
            aria-label="New channel"
            title="New channel"
            aria-pressed={paneOpen && pane.kind === 'new-channel'}
            onClick={() => show({ kind: 'new-channel' })}
          >
            +
          </button>
        </div>
        <ul>{active.map(channelLink)}</ul>
        {archived.length > 0 && (
          <details className="archived" open={!!current?.archived || undefined}>
            <summary>Archived ({archived.length})</summary>
            <ul>{archived.map(channelLink)}</ul>
          </details>
        )}
        <h2>People and agents</h2>
        <ul className="people">
          {people.map((p) => (
            <li key={p.handle}>
              <Author handle={p.handle} kind={p.kind} onOpen={() => show({ kind: 'profile', handle: p.handle })} />
            </li>
          ))}
        </ul>
        <div className="me">
          <Author handle={me.handle} kind={me.kind} onOpen={() => show({ kind: 'profile', handle: me.handle })} />
          <SignOut />
        </div>
      </nav>

      <main className="channel" aria-label={onRecent ? 'Recent posts' : (channel ?? 'Channel')}>
        <header className="channel-head">
          {onRecent ? (
            <>
              <h1>Recent</h1>
              <p className="topic">The newest posts of every channel, newest first.</p>
            </>
          ) : (
            <>
              <h1 className="channel-name">{channel ?? ''}</h1>
              {current?.archived && <span className="badge">archived</span>}
              {current?.topic && <p className="topic">{current.topic}</p>}
            </>
          )}
          <span className="spacer" />
          {channel && (
            <>
              <button
                className="quiet"
                aria-pressed={paneOpen && pane.kind === 'channel' && pane.name === channel}
                onClick={() => {
                  if (paneOpen && pane.kind === 'channel' && pane.name === channel) setPaneOpen(false)
                  else show({ kind: 'channel', name: channel })
                }}
              >
                About
              </button>
              <button
                className="quiet"
                aria-pressed={paneOpen && pane.kind === 'scratchpad'}
                onClick={() => {
                  if (paneOpen && pane.kind === 'scratchpad') setPaneOpen(false)
                  else show({ kind: 'scratchpad' })
                }}
              >
                Scratchpad
              </button>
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
              Dismiss
            </button>
          </div>
        )}
        {onRecent && <Recent ctx={recentCtx} ref={recent} onError={reportError} />}
        {channel && (
          <>
            <Stream key={`stream-${channel}`} channel={channel} ctx={ctx} ref={stream} onError={reportError} />
            {current?.archived ? (
              <div className="archived-note" role="status">
                <p>This channel is archived: its posts stay readable, and nothing new can be written in it.</p>
                <button className="quiet" onClick={() => show({ kind: 'channel', name: current.name })}>
                  About this channel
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
              />
            )}
          </>
        )}
      </main>

      {paneOpen && (pane.kind !== 'scratchpad' || channel) && (
        <aside className="pane" aria-label={paneTitle(pane)}>
          <header className="pane-head">
            <h2>{paneTitle(pane)}</h2>
            {pane.kind !== 'scratchpad' && channel && (
              <button className="quiet" onClick={() => setPane({ kind: 'scratchpad' })}>
                Back to the scratchpad
              </button>
            )}
            <button
              className="quiet close"
              aria-label="Close the side pane"
              onClick={() => {
                setPaneOpen(false)
                if (route.page === 'vault') go(lastChannel ? channelUrl(lastChannel) : '/recent')
              }}
            >
              Close
            </button>
          </header>
          <div className="pane-body">
            {pane.kind === 'scratchpad' && channel && (
              <Scratchpads
                channel={channel}
                me={me.handle}
                kinds={kinds}
                version={padVersion}
                open={open}
                openProfile={(h) => show({ kind: 'profile', handle: h })}
              />
            )}
            {pane.kind === 'note' && <NoteView path={pane.path} open={open} />}
            {pane.kind === 'file' && <FileView url={pane.url} name={pane.name} />}
            {pane.kind === 'profile' && <ProfileView handle={pane.handle} open={open} />}
            {pane.kind === 'post' && <PostView id={pane.id} ctx={ctx} />}
            {pane.kind === 'channel' &&
              (shownChannel ? (
                <ChannelAbout
                  key={shownChannel.name}
                  channel={shownChannel}
                  kinds={kinds}
                  open={open}
                  openProfile={(h) => show({ kind: 'profile', handle: h })}
                  onChanged={updateChannel}
                />
              ) : (
                <p className="hint">This channel isn’t in the vault (any more).</p>
              ))}
            {pane.kind === 'move' && <MovePost key={pane.post.id} post={pane.post} channels={channels} />}
            {pane.kind === 'new-channel' && (
              <NewChannel
                taken={channels.map((c) => c.name)}
                onCreated={(c) => {
                  updateChannel(c)
                  show({ kind: 'channel', name: c.name })
                  go(channelUrl(c.name))
                }}
              />
            )}
          </div>
        </aside>
      )}
    </div>
  )
}

function paneTitle(v: PaneView): string {
  switch (v.kind) {
    case 'scratchpad':
      return 'Scratchpad'
    case 'note':
      return 'Document'
    case 'file':
      return 'Attachment'
    case 'profile':
      return 'Profile'
    case 'post':
      return 'Post'
    case 'channel':
      return 'About the channel'
    case 'new-channel':
      return 'New channel'
    case 'move':
      return 'Move a post'
  }
}
