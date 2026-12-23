// The rail's channels as this participant files them (D24): their own folders, at most three
// deep, and their own names for channels. Nobody else sees it. Channels and folders are dragged
// into folders (or out, to the rail's top level); the channel's pane does the same by keyboard.
import { useRef, useState, type DragEvent, type FormEvent, type ReactNode } from 'react'
import type { ChannelLayout } from './api'
import { plural, t } from './i18n'
import {
  MAX_DEPTH,
  MAX_NAME,
  addFolder,
  canMoveFolder,
  depth,
  folderNameProblem,
  folderOf,
  leaf,
  moveFolder,
  parentOf,
  removeFolder,
  setEntry,
  shownName,
  tree,
  type FolderNode,
} from './layout'

const CLOSED = 'sideband.closed-folders'
const CHANNEL = 'application/x-sideband-channel'
const FOLDER = 'application/x-sideband-folder'

function useClosed() {
  const [closed, setClosed] = useState<Set<string>>(() => {
    try {
      return new Set(JSON.parse(localStorage.getItem(CLOSED) ?? '[]'))
    } catch {
      return new Set()
    }
  })
  const toggle = (path: string) =>
    setClosed((c) => {
      const n = new Set(c)
      if (!n.delete(path)) n.add(path)
      if (n.size) localStorage.setItem(CLOSED, JSON.stringify([...n]))
      else localStorage.removeItem(CLOSED)
      return n
    })
  return [closed, toggle] as const
}

type Naming = { kind: 'new'; parent: string } | { kind: 'rename'; path: string }

/** A folder's name, typed in place. */
function FolderName({
  layout,
  parent,
  initial,
  onDone,
}: {
  layout: ChannelLayout
  parent: string
  initial: string
  onDone: (name: string | null) => void
}) {
  const [name, setName] = useState(initial)
  // Enter, Escape and leaving the field each end it; only the first counts.
  const ended = useRef(false)
  const done = (n: string | null) => {
    if (ended.current) return
    ended.current = true
    onDone(n)
  }
  const except = initial ? (parent ? `${parent}/${initial}` : initial) : undefined
  const problem = name.trim() === initial ? null : folderNameProblem(name, parent, layout, except)
  const submit = (e: FormEvent) => {
    e.preventDefault()
    if (name.trim() === initial) done(null)
    else if (!problem) done(name.trim())
  }
  return (
    <form className="folder-name" onSubmit={submit}>
      <input
        value={name}
        onChange={(e) => setName(e.target.value)}
        onKeyDown={(e) => e.key === 'Escape' && done(null)}
        onBlur={() => done(problem || name.trim() === initial || !name.trim() ? null : name.trim())}
        aria-label={t('Folder name')}
        aria-invalid={!!problem}
        placeholder={t('Folder name')}
        autoFocus
      />
      {problem && name.trim() && <span className="error">{problem}</span>}
    </form>
  )
}

/** How many posts are new to you (D27), in a channel or a closed folder; nothing for none. */
export function UnreadCount({ n }: { n: number }) {
  if (n <= 0) return null
  const words = plural(n, '{n} unread post', '{n} unread posts')
  return (
    <span className="count unread" role="img" aria-label={words} title={words}>
      {n}
    </span>
  )
}

export function ChannelTree({
  layout,
  channels,
  naming,
  setNaming,
  unread,
  onLayout,
  channelLink,
}: {
  layout: ChannelLayout
  /** The channels to show (open ones), by real name. */
  channels: string[]
  naming: Naming | null
  setNaming: (n: Naming | null) => void
  /** How many posts a channel has that you haven't read (D27): a closed folder shows the sum. */
  unread: (name: string) => number
  onLayout: (l: ChannelLayout) => void
  channelLink: (name: string, label: string, drag: (e: DragEvent) => void) => ReactNode
}) {
  const [closed, toggle] = useClosed()
  const [over, setOver] = useState<string | null>(null)
  const root = tree(layout, channels)

  const dragChannel = (name: string) => (e: DragEvent) => {
    e.dataTransfer.setData(CHANNEL, name)
    e.dataTransfer.effectAllowed = 'move'
  }
  const dragFolder = (path: string) => (e: DragEvent) => {
    e.stopPropagation()
    e.dataTransfer.setData(FOLDER, path)
    e.dataTransfer.effectAllowed = 'move'
  }
  // Which folder a drop lands in; null where it can't.
  const accepts = (e: DragEvent) => e.dataTransfer.types.includes(CHANNEL) || e.dataTransfer.types.includes(FOLDER)
  const dropProps = (target: string) => ({
    onDragOver: (e: DragEvent) => {
      if (!accepts(e)) return
      e.preventDefault()
      e.stopPropagation()
      setOver(target)
    },
    onDragLeave: (e: DragEvent) => {
      if (!e.currentTarget.contains(e.relatedTarget as Node)) setOver((o) => (o === target ? null : o))
    },
    onDrop: (e: DragEvent) => {
      e.preventDefault()
      e.stopPropagation()
      setOver(null)
      const ch = e.dataTransfer.getData(CHANNEL)
      const f = e.dataTransfer.getData(FOLDER)
      if (ch && folderOf(layout, ch) !== target) onLayout(setEntry(layout, ch, { folder: target || undefined }))
      if (f && canMoveFolder(layout, f, target)) onLayout(moveFolder(layout, f, target ? `${target}/${leaf(f)}` : leaf(f)))
    },
  })

  const newFolder = (parent: string) =>
    naming?.kind === 'new' && naming.parent === parent ? (
      <li className="folder">
        <FolderName
          layout={layout}
          parent={parent}
          initial=""
          onDone={(name) => {
            setNaming(null)
            if (name) onLayout(addFolder(layout, parent, name))
          }}
        />
      </li>
    ) : null

  const remove = (n: FolderNode) => {
    const full = layout.folders.some((f) => f.startsWith(`${n.path}/`)) || Object.values(layout.channels).some((e) => e.folder === n.path)
    if (!full || confirm(t('Remove the folder {name}? What is in it moves up one level.', { name: n.name }))) onLayout(removeFolder(layout, n.path))
  }

  const unreadIn = (n: FolderNode): number =>
    n.channels.reduce((a, c) => a + unread(c), 0) + n.folders.reduce((a, f) => a + unreadIn(f), 0)

  const folder = (n: FolderNode): ReactNode => {
    const open = !closed.has(n.path)
    const renaming = naming?.kind === 'rename' && naming.path === n.path
    return (
      <li key={`f:${n.path}`} className={`folder${over === n.path ? ' drop' : ''}`} {...dropProps(n.path)}>
        {renaming ? (
          <FolderName
            layout={layout}
            parent={parentOf(n.path)}
            initial={n.name}
            onDone={(name) => {
              setNaming(null)
              if (name) onLayout(moveFolder(layout, n.path, parentOf(n.path) ? `${parentOf(n.path)}/${name}` : name))
            }}
          />
        ) : (
          <div className="folder-row" draggable onDragStart={dragFolder(n.path)}>
            <button className="folder-toggle" aria-expanded={open} onClick={() => toggle(n.path)} title={n.path}>
              <span className="caret" aria-hidden="true">
                {open ? '▾' : '▸'}
              </span>
              <span className="name">{n.name}</span>
              {!open && <UnreadCount n={unreadIn(n)} />}
            </button>
            <span className="folder-actions">
              {depth(n.path) < MAX_DEPTH && (
                <button
                  className="quiet"
                  aria-label={t('New folder in {name}', { name: n.name })}
                  title={t('New folder in {name}', { name: n.name })}
                  onClick={() => {
                    if (!open) toggle(n.path)
                    setNaming({ kind: 'new', parent: n.path })
                  }}
                >
                  +
                </button>
              )}
              <button
                className="quiet"
                aria-label={t('Rename the folder {name}', { name: n.name })}
                title={t('Rename')}
                onClick={() => setNaming({ kind: 'rename', path: n.path })}
              >
                ✎
              </button>
              <button
                className="quiet"
                aria-label={t('Remove the folder {name}', { name: n.name })}
                title={t('Remove')}
                onClick={() => remove(n)}
              >
                ×
              </button>
            </span>
          </div>
        )}
        {open && (
          <ul>
            {n.channels.map((c) => channelLink(c, shownName(layout, c), dragChannel(c)))}
            {newFolder(n.path)}
            {n.folders.map(folder)}
          </ul>
        )}
      </li>
    )
  }

  return (
    <ul className={`channel-tree${over === '' ? ' drop' : ''}`} {...dropProps('')}>
      {root.channels.map((c) => channelLink(c, shownName(layout, c), dragChannel(c)))}
      {newFolder('')}
      {root.folders.map(folder)}
    </ul>
  )
}

/** In a channel's pane: the name this participant gives it, and the folder they keep it in. */
export function OwnPlace({
  channel,
  layout,
  onLayout,
}: {
  channel: string
  layout: ChannelLayout
  onLayout: (l: ChannelLayout) => Promise<boolean>
}) {
  const saved = layout.channels[channel]?.name ?? ''
  const [name, setName] = useState(saved)
  const [busy, setBusy] = useState(false)
  const folder = folderOf(layout, channel)

  const save = async (change: { name?: string; folder?: string }) => {
    setBusy(true)
    await onLayout(setEntry(layout, channel, change))
    setBusy(false)
  }
  const saveName = (e: FormEvent) => {
    e.preventDefault()
    if (name.trim() !== saved) void save({ name: name.trim() })
  }

  return (
    <section className="own-place" aria-label={t('For you')}>
      <h4>{t('For you')}</h4>
      <p className="hint">{t('Only you see these: everyone else, and every agent, knows the channel as {name}.', { name: channel })}</p>
      <form className="own-name" onSubmit={saveName}>
        <label>
          {t('Name shown to you')}
          <input value={name} onChange={(e) => setName(e.target.value)} placeholder={channel} maxLength={MAX_NAME} />
        </label>
        <button type="submit" className="quiet" disabled={busy || name.trim() === saved}>
          {t('Save')}
        </button>
      </form>
      <label>
        {t('Folder')}
        <select value={folder} disabled={busy} onChange={(e) => void save({ folder: e.target.value || undefined })}>
          <option value="">{t('(top level)')}</option>
          {layout.folders.map((f) => (
            <option key={f} value={f}>
              {f.split('/').join(' › ')}
            </option>
          ))}
        </select>
      </label>
    </section>
  )
}

export type { Naming }
