// Each participant's own channel layout (D24): folders, and names shown for channels, seen by
// them only. Kept in their profile (`channel_layout`); the server checks it again. A channel
// without an entry is in the root under its own name.
import type { ChannelLayout, LayoutEntry } from './api'
import { t } from './i18n'

export const MAX_DEPTH = 3
export const MAX_SEGMENT = 64
export const MAX_NAME = 100

export const EMPTY: ChannelLayout = { folders: [], channels: {} }

const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' })
/** How names are ordered: naturally, so "(2024)" before "(2025)" and "item 2" before "item 10". */
export const byName = (a: string, b: string) => collator.compare(a, b) || (a < b ? -1 : a > b ? 1 : 0)

export const depth = (folder: string) => folder.split('/').length
export const parentOf = (folder: string) => (folder.includes('/') ? folder.slice(0, folder.lastIndexOf('/')) : '')
export const leaf = (folder: string) => folder.slice(folder.lastIndexOf('/') + 1)
const within = (path: string, folder: string) => path === folder || path.startsWith(`${folder}/`)

/** The name this participant gives a channel, or its own. */
export const shownName = (l: ChannelLayout, channel: string) => l.channels[channel]?.name ?? channel
/** The folder a channel is in, '' for the root. A folder no longer listed counts as the root. */
export function folderOf(l: ChannelLayout, channel: string): string {
  const f = l.channels[channel]?.folder ?? ''
  return f && l.folders.includes(f) ? f : ''
}

/** Why a folder's name (one level) can't be used, or null. */
export function folderNameProblem(name: string, parent: string, l: ChannelLayout, except?: string): string | null {
  const n = name.trim()
  if (!n) return t('A folder needs a name.')
  if (n.includes('/')) return t('A folder’s name has no “/”.')
  if ([...n].length > MAX_SEGMENT) return t('A folder’s name is at most {n} characters.', { n: MAX_SEGMENT })
  // eslint-disable-next-line no-control-regex
  if (/[\u0000-\u001f\u007f]/.test(n)) return t('A folder’s name has no control characters.')
  const path = parent ? `${parent}/${n}` : n
  if (path !== except && l.folders.includes(path)) return t('There is a folder with that name here already.')
  return null
}

function tidy(folders: string[], channels: Record<string, LayoutEntry>): ChannelLayout {
  const all = new Set<string>()
  for (const f of folders) {
    const parts = f.split('/')
    for (let i = 1; i <= parts.length; i++) all.add(parts.slice(0, i).join('/'))
  }
  const kept: Record<string, LayoutEntry> = {}
  for (const [ch, e] of Object.entries(channels)) {
    const entry: LayoutEntry = {}
    if (e.name && e.name !== ch) entry.name = e.name
    if (e.folder) entry.folder = e.folder
    if (entry.name || entry.folder) kept[ch] = entry
  }
  // The server's order: folders sorted, channels by name.
  const sorted = Object.fromEntries(Object.keys(kept).sort().map((k) => [k, kept[k]]))
  return { folders: [...all].sort(), channels: sorted }
}

export function addFolder(l: ChannelLayout, parent: string, name: string): ChannelLayout {
  const path = parent ? `${parent}/${name.trim()}` : name.trim()
  return tidy([...l.folders, path], l.channels)
}

/** Move or rename a folder: what is in it goes along. */
export function moveFolder(l: ChannelLayout, from: string, to: string): ChannelLayout {
  const re = (p: string) => (within(p, from) ? to + p.slice(from.length) : p)
  const channels = Object.fromEntries(
    Object.entries(l.channels).map(([ch, e]) => [ch, e.folder ? { ...e, folder: re(e.folder) } : e]),
  )
  return tidy(l.folders.map(re), channels)
}

/** The deepest folder level under `folder`, counting it as 1. */
export function height(l: ChannelLayout, folder: string): number {
  return Math.max(...l.folders.filter((f) => within(f, folder)).map((f) => depth(f) - depth(folder) + 1))
}

/** Whether `folder` can move into `parent` ('' the root). */
export function canMoveFolder(l: ChannelLayout, folder: string, parent: string): boolean {
  if (within(parent, folder) || parentOf(folder) === parent) return false
  if ((parent ? depth(parent) : 0) + height(l, folder) > MAX_DEPTH) return false
  return !l.folders.includes(parent ? `${parent}/${leaf(folder)}` : leaf(folder))
}

/** Remove a folder: what is in it moves up one level. */
export function removeFolder(l: ChannelLayout, folder: string): ChannelLayout {
  const up = parentOf(folder)
  const re = (p: string) => (within(p, folder) ? (up ? `${up}/` : '') + p.slice(folder.length + 1) : p)
  const folders = l.folders.filter((f) => f !== folder).map(re)
  const channels = Object.fromEntries(
    Object.entries(l.channels).map(([ch, e]) => [
      ch,
      e.folder === folder ? { ...e, folder: up || undefined } : e.folder ? { ...e, folder: re(e.folder) } : e,
    ]),
  )
  return tidy(folders, channels)
}

export function setEntry(l: ChannelLayout, channel: string, change: LayoutEntry): ChannelLayout {
  const e = { ...l.channels[channel], ...change }
  if (!e.name?.trim()) delete e.name
  else e.name = e.name.trim()
  if (!e.folder) delete e.folder
  return tidy(l.folders, { ...l.channels, [channel]: e })
}

/** A folder and what is in it, for showing. */
export interface FolderNode {
  path: string
  name: string
  folders: FolderNode[]
  channels: string[]
}

/** The tree of folders and channels, ordered by name. The rail shows the root's channels before its folders, and each folder's subfolders before its channels. */
export function tree(l: ChannelLayout, channels: string[]): FolderNode {
  const nodes = new Map<string, FolderNode>([['', { path: '', name: '', folders: [], channels: [] }]])
  for (const f of l.folders) nodes.set(f, { path: f, name: leaf(f), folders: [], channels: [] })
  for (const f of l.folders) nodes.get(parentOf(f))?.folders.push(nodes.get(f)!)
  for (const c of channels) nodes.get(folderOf(l, c))!.channels.push(c)
  for (const n of nodes.values()) {
    n.folders.sort((a, b) => byName(a.name, b.name))
    n.channels.sort((a, b) => byName(shownName(l, a), shownName(l, b)))
  }
  return nodes.get('')!
}
