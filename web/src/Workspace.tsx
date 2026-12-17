// The signed-in layout: channels and people, the stream with the composer, and a side pane
// for the scratchpad or whatever was opened.
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { api, ApiError, encodePath, type Channel, type Me, type Kind, type Participant, type Post as PostT } from './api'
import { Composer } from './Composer'
import { useLiveEvents, type LiveEvent } from './events'
import { SignOut } from './Gate'
import { Author } from './Post'
import { FileView, NoteView, PostView, ProfileView, type PaneView } from './Pane'
import { go, type Route } from './route'
import { Scratchpads } from './Scratchpad'
import { Stream, type StreamHandle } from './Stream'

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

  const channel = route.page === 'channel' ? route.channel : (lastChannel ?? channels[0]?.name ?? null)

  useEffect(() => {
    api.channels().then((r) => setChannels(r.channels)).catch((e: ApiError) => setProblem(e.message))
    api.participants().then((r) => setPeople(r.participants)).catch((e: ApiError) => setProblem(e.message))
  }, [])

  useEffect(() => {
    if (route.page === 'channel') setLastChannel(route.channel)
    if (route.page === 'vault') {
      setPane({ kind: 'note', path: route.path })
      setPaneOpen(true)
    }
    if (route.page === 'home' && channels.length) go(`/c/${encodeURIComponent(channels[0].name)}`, true)
  }, [route, channels])

  useEffect(() => setReplyTo(null), [channel])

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
        if (!stream.current?.reveal(id)) show({ kind: 'post', id })
      },
    }),
    [show],
  )
  const reportError = useCallback((m: string) => setProblem(m), [])

  useLiveEvents((e: LiveEvent) => {
    switch (e.type) {
      case 'ready':
        if (channel && e.last_seq[channel]) stream.current?.catchUp(e.last_seq[channel])
        break
      case 'post':
        if (e.channel === channel) stream.current?.catchUp(e.seq)
        setChannels((cs) => cs.map((c) => (c.name === e.channel ? { ...c, last_seq: Math.max(c.last_seq, e.seq) } : c)))
        break
      case 'scratchpad':
        if (e.channel === channel) setPadVersion((v) => v + 1)
        break
      case 'participant':
        api.participants().then((r) => setPeople(r.participants)).catch(() => {})
        break
      case 'lagged':
        if (channel) stream.current?.catchUp(Number.MAX_SAFE_INTEGER)
        setPadVersion((v) => v + 1)
        break
      case 'external':
        if (e.action === 'flagged') setExternal(`${e.path} was ${e.kind} outside Sideband. Posts are history: the stream keeps what was published.`)
        break
    }
  })

  const ctx = { me: me.handle, kinds, open, reply: setReplyTo }
  const current = channels.find((c) => c.name === channel)

  return (
    <div className={`workspace${paneOpen ? ' with-pane' : ''}`}>
      <nav className="rail" aria-label="Channels and people">
        <p className="wordmark">Sideband</p>
        <h2>Channels</h2>
        <ul>
          {channels.map((c) => (
            <li key={c.name}>
              <a
                href={`/c/${encodeURIComponent(c.name)}`}
                aria-current={c.name === channel ? 'page' : undefined}
                onClick={(e) => {
                  e.preventDefault()
                  go(`/c/${encodeURIComponent(c.name)}`)
                }}
              >
                #{c.name}
              </a>
            </li>
          ))}
        </ul>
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

      <main className="channel" aria-label={channel ? `#${channel}` : 'Channel'}>
        <header className="channel-head">
          <h1>#{channel ?? ''}</h1>
          {current?.topic && <p className="topic">{current.topic}</p>}
          <span className="spacer" />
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
        {channel && (
          <>
            <Stream key={channel} channel={channel} ctx={ctx} ref={stream} onError={reportError} />
            <Composer
              key={channel}
              channel={channel}
              kinds={kinds}
              replyTo={replyTo}
              clearReply={() => setReplyTo(null)}
              open={open}
              onPublished={(seq) => stream.current?.catchUp(seq)}
            />
          </>
        )}
      </main>

      {paneOpen && channel && (
        <aside className="pane" aria-label={paneTitle(pane)}>
          <header className="pane-head">
            <h2>{paneTitle(pane)}</h2>
            {pane.kind !== 'scratchpad' && (
              <button className="quiet" onClick={() => setPane({ kind: 'scratchpad' })}>
                Back to the scratchpad
              </button>
            )}
            <button
              className="quiet close"
              aria-label="Close the side pane"
              onClick={() => {
                setPaneOpen(false)
                if (route.page === 'vault') go(`/c/${encodeURIComponent(channel)}`)
              }}
            >
              Close
            </button>
          </header>
          <div className="pane-body">
            {pane.kind === 'scratchpad' && (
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
  }
}
