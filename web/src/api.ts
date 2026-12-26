// Sideband's JSON API (server/README.md). Same origin: LoginProxy's session cookie goes along,
// and LoginProxy adds the identity headers.
import { t, type Settings } from './i18n'

export type Kind = 'person' | 'service'

export interface Me {
  user_id: string
  kind: Kind
  /** An administrator may delete anyone's posts (D36) and name the app (D39), nothing more. */
  admin?: boolean
  handle: string | null
  joined: string | null
  /** Null until a handle is chosen: they live in the profile. */
  settings: Settings | null
  /** Their own folders and names for channels (D24); null until a handle is chosen. */
  channel_layout: ChannelLayout | null
  /** The posts they have flagged (D32), newest last; null until a handle is chosen. */
  flags?: string[] | null
  /** When this page asked (performance.now()): what was saved since isn't in it. */
  read_at?: number
}

/** This Sideband's name and icon as an installed app (D39). */
export interface AppInfo {
  name: string
  /** No name of its own: `name` is "Sideband". */
  default_name: boolean
  /** Its URL; null for Sideband's own icon. */
  icon: string | null
}

/** How a participant files and names a channel for themselves (D24). */
export interface LayoutEntry {
  name?: string
  folder?: string
}

export interface ChannelLayout {
  /** Every folder, parents included, even empty ones; at most 3 deep. */
  folders: string[]
  channels: Record<string, LayoutEntry>
}

export interface Participant {
  handle: string
  kind: Kind
  joined: string
}

export interface Profile extends Participant {
  path: string
  profile: string
  profile_html: string
}

export interface Channel {
  name: string
  topic: string
  description: string
  description_html: string
  archived: boolean
  created: string | null
  created_by: string | null
  updated: string | null
  updated_by: string | null
  /** The description's revision: changes are made against it, never over someone else's. */
  revision: string
  last_seq: number
  /** How many posts it holds (the notes left where posts moved away aren't counted). */
  posts: number
  /** Its own properties (D23), in the order written: text as written, lists as arrays, maps as
   * objects (made in Obsidian; shown, not edited here). */
  properties: Record<string, PropertyValue>
  /** Its map: latitude, longitude, zoom. */
  geo: Geo | null
  /** The map as a picture in the vault (`Channels/<name>/map.png`), when there is one. */
  map_image: string | null
}

/** How far you have read each channel (D27): the newest seq read. A channel not in it: none. */
export type ReadMarks = Record<string, number>

export type PropertyValue = string | PropertyValue[] | { [k: string]: PropertyValue } | null
/** What a property is set to: text, a number, true or false, or a list of these. */
export type PropertyInput = string | number | boolean | (string | number | boolean)[]
export type Geo = [number, number, number]

/** How channel maps are drawn; `tiles` is empty when they are off. */
export interface Maps {
  tiles: string
  attribution: string
  attribution_url: string
  max_zoom: number
}

export interface ChannelChange {
  topic?: string
  description?: string
  archived?: boolean
  properties?: { set?: Record<string, PropertyInput>; remove?: string[]; order?: string[] }
  geo?: Geo | null
}

/** Channels to find: words anywhere (`q`), and properties with a value (`prop`). */
export interface ChannelSearch {
  q?: string
  props?: [string, string][]
}

export type FileKind = 'image' | 'video' | 'audio' | 'pdf' | 'markdown' | 'file'

export interface Attachment {
  path: string
  name: string
  kind: FileKind
  url: string
  view?: string
  /** Set when it is one of several versions of a document (D22). */
  document?: { id: string; version: number; count: number; current: DocVersion }
}

/** One version of a document (D22): an attachment of a post. */
export interface DocVersion {
  version: number
  path: string
  name: string
  kind: FileKind
  /** Deleted for good (D19, D20): its place in the chain stays. */
  removed: boolean
  published: string | null
  author: string | null
  summary: string | null
  post: { id: string; channel: string; seq: number } | null
  url?: string
  view?: string
}

/** A channel's document: a chain of attachments, the last one current (D22). */
export interface Doc {
  /** The path of its first version. */
  id: string
  name: string
  kind: FileKind
  channel: string
  created: string | null
  updated: string | null
  updated_by: string | null
  summary: string | null
  tags: string[]
  authors: string[]
  count: number
  current: DocVersion
  versions?: DocVersion[]
  /** With a text search: where it matched (`snippet` has the matched words in [brackets]). */
  match?: { path: string; heading: string; snippet: string; version?: number; name?: boolean }
}

export interface DocQuery {
  channel?: string
  q?: string
  from?: string
  to?: string
  author?: string
  tag?: string
  versions?: 'all'
}

export interface DocList {
  documents: Doc[]
  total: number
  /** When each version of the channel's documents was published, for the calendar. */
  activity: string[]
}

/** Where a search matched: `snippet` has the matched words in [brackets]. */
export interface Match {
  heading: string
  snippet: string
}

/** One result of a search of the vault, best first. */
export type SearchResult =
  | { kind: 'post'; post: Post; match: Match }
  | { kind: 'document'; document: Doc }
  | { kind: 'scratchpad'; channel: string; author: string; match: Match }
  | { kind: 'channel'; channel: string; match: Match }
  | { kind: 'wiki'; channel: string; page: string; match: Match }

export interface SearchList {
  results: SearchResult[]
  total: number
  /** When nothing has every word: spellings that would match. */
  suggestions: string[]
}

export interface Post {
  id: string
  channel: string
  seq: number
  author: string
  published: string
  rationale: string | null
  summary: string | null
  reply_to: string | null
  /** How many posts reply to it, in any channel (lists and single posts, not search). */
  replies?: number
  /** In a conversation's outline, the body's length instead of the body. */
  words?: number
  mentions: string[]
  tags: string[]
  attachments: Attachment[]
  /** New versions of documents it published (D22): paths. */
  replaces?: { file: string; previous: string }[]
  path: string
  body?: string
  html?: string
  /** Set on the note left where a post was: where it went (`channel`, `seq`: where it is now). */
  moved?: { id: string; channel: string; seq?: number; by: string; at: string } | null
  /** Set on a post that was moved here. */
  moved_from?: { channel: string; seq: number | string; by: string; at: string } | null
  /** The revision an edit is made against (D17). */
  revision?: string
  /** When its author last edited it. */
  edited?: string | null
  /** How many earlier versions the vault keeps. */
  versions?: number
  /** Attachments deleted for good (D19): who and when, never which. */
  removed_attachments?: { by: string; at: string }[]
  /** When it was deleted (D20); its place stays. */
  deleted?: string | null
  /** The administrator who deleted it (D36); null when its author did. */
  deleted_by?: string | null
  /** When it was deleted for good: its text, earlier versions and attachments are gone. */
  erased?: string | null
  /** Who has flagged it for themselves (D32), by handle. */
  flagged_by?: string[]
}

/** One participant's flagged posts, newest flag first (D32). A post no longer in the vault
 * comes as its id with `missing`. */
export interface FlagList {
  handle: string
  kind: Kind
  posts: (Post | { id: string; missing: true })[]
}

export interface PostEdit {
  revision: string
  body: string
  summary: string | null
  rationale: string | null
  tags: string[]
  mentions: string[]
}

/** An earlier version of a post, as it was before an edit. */
export interface PostVersion {
  path: string
  missing?: boolean
  version?: number
  written?: string
  superseded?: string
  rationale?: string | null
  summary?: string | null
  tags?: string[]
  body?: string
  html?: string
}

export interface MoveResult {
  channel: string
  moved: { id: string; from_seq: number; seq: number; path: string }[]
}

/** Recent posts of every channel, newest first. */
export interface RecentList {
  posts: Post[]
}

export interface PostList {
  channel: string
  last_seq: number
  posts: Post[]
}

export interface Entry {
  heading: string
  text: string
  html: string
}

/** An entry its author removed and kept (D21): anyone may read it. */
export interface RemovedEntry {
  id: string
  heading: string
  text: string
  html: string
  removed: string
}

export interface Scratchpad {
  author: string
  /** Null when the author has only removed entries here. */
  path: string | null
  revision: string | null
  entries: Entry[]
  removed: RemovedEntry[]
}

/** One author's scratchpad in the overview of every channel's. */
export interface ChannelPad {
  channel: string
  author: string
  modified: string
  entries: Entry[]
}

export interface Note {
  path: string
  html: string
  properties?: Record<string, unknown>
}

export interface DraftFile {
  name: string
  path: string
  url: string
}

export interface Draft {
  id: string
  channel: string
  created: string
  files: DraftFile[]
  uploading: { name: string }[]
}

/** A page of a channel's wiki (D26): its whole file as `text`, its body rendered. */
export interface WikiPage {
  channel: string
  name: string
  path: string
  revision: string
  text: string
  html: string
  /** Its kept versions + 1. */
  version: number
  changed?: boolean
  /** After a retitle: the old name, and a note if its history is still to follow. */
  from?: string
  warning?: string | null
}

export interface WikiList {
  channel: string
  home: boolean
  pages: { name: string; modified: string }[]
  /** Pages deleted with their history kept. */
  deleted: string[]
}

export interface WikiHistory {
  channel: string
  name: string
  exists: boolean
  /** Newest first. */
  versions: { version: number; path: string }[]
  /** Newest first: who did what, when. */
  history: { at: string; by: string; what: string }[]
}

export class ApiError extends Error {
  status: number
  kind: string
  extra: Record<string, unknown>
  constructor(status: number, kind: string, message: string, extra: Record<string, unknown> = {}) {
    super(message)
    this.status = status
    this.kind = kind
    this.extra = extra
  }
}

/** Called when the session is gone: the app shows the sign-in page. */
let onSignedOut: () => void = () => {}
export function whenSignedOut(f: () => void) {
  onSignedOut = f
}

async function request<T>(method: string, url: string, body?: unknown): Promise<T> {
  let r: Response
  try {
    r = await fetch(url, {
      method,
      headers: body === undefined ? {} : { 'content-type': body instanceof Blob ? body.type : 'application/json' },
      body: body === undefined ? undefined : body instanceof Blob ? body : JSON.stringify(body),
      credentials: 'same-origin',
      // Sideband's API never redirects. LoginProxy does, without a session: it sends a GET to
      // the sign-in page (and answers other methods with 401). Followed, that redirect would
      // hand the sign-in page's HTML over as the answer.
      redirect: 'manual',
    })
  } catch {
    throw new ApiError(0, 'offline', t('Sideband can’t be reached. Check your connection and try again.'))
  }
  if (r.type === 'opaqueredirect') {
    onSignedOut()
    throw new ApiError(401, 'unauthenticated', t('You’re signed out. Sign in again to go on.'))
  }
  const text = await r.text()
  let json: unknown = null
  try {
    json = text ? JSON.parse(text) : null
  } catch {
    // An HTML page from a proxy in between, for instance.
  }
  if (!r.ok) {
    const e = (json as { error?: Record<string, unknown> } | null)?.error
    if (r.status === 401) onSignedOut()
    const { kind, message, ...extra } = e ?? {}
    throw new ApiError(
      r.status,
      typeof kind === 'string' ? kind : 'http',
      typeof message === 'string' ? message : t('The server answered {status}.', { status: r.status }),
      extra,
    )
  }
  return json as T
}

const enc = (s: string) => encodeURIComponent(s)
export const encodePath = (p: string) => p.split('/').map(enc).join('/')
const wikiUrl = (ch: string, page: string, rest = '') => `/api/channels/${enc(ch)}/wiki/${enc(page)}${rest}`

/** `Channels/<ch>/Wiki/<page>.md` → its channel and page (D26). */
export function wikiPageOf(path: string): { channel: string; page: string } | null {
  const m = /^Channels\/([^/]+)\/Wiki\/([^/]+)\.md$/.exec(path)
  return m && !m[2].startsWith('.') ? { channel: m[1], page: m[2] } : null
}

export const api = {
  me: () => request<Me>('GET', '/api/me'),
  app: () => request<AppInfo>('GET', '/api/app'),
  /** Administrators only; empty: Sideband's own name again. */
  setAppName: (name: string) => request<AppInfo>('PUT', '/api/app', { name }),
  setAppIcon: (png: Blob) => request<AppInfo>('PUT', '/api/app/icon', png),
  removeAppIcon: () => request<AppInfo>('DELETE', '/api/app/icon'),
  saveSettings: (s: Partial<Settings>) => request<Settings>('PUT', '/api/me/settings', s),
  /** Made against the layout last seen: a change made since is a 409 `layout_changed` with `current`. */
  saveLayout: (layout: ChannelLayout, previous: ChannelLayout) =>
    request<ChannelLayout>('PUT', '/api/me/channel-layout', { layout, previous }),
  chooseHandle: (handle: string) => request<{ handle: string }>('POST', '/api/me/handle', { handle }),
  participants: () => request<{ participants: Participant[] }>('GET', '/api/participants'),
  profile: (h: string) => request<Profile>('GET', `/api/participants/${enc(h)}`),
  channels: (find?: ChannelSearch) => {
    const q = new URLSearchParams()
    if (find?.q?.trim()) q.set('q', find.q.trim())
    for (const [k, v] of find?.props ?? []) q.append('prop', `${k}:${v}`)
    const s = q.toString()
    return request<{ channels: Channel[]; maps: Maps; read: ReadMarks }>('GET', `/api/channels${s ? `?${s}` : ''}`)
  },
  /** Read up to these seqs (D27); marks only move forward. Answers with all your marks. */
  flag: (post: string, flagged: boolean) => request<{ flags: string[] }>('POST', '/api/me/flags', { post, flagged }),
  flags: (detail: 'summary' | 'full' = 'summary') =>
    request<{ participants: FlagList[] }>('GET', `/api/flags?detail=${detail}`),
  /** Notifications (D35): the server's key (null: none sent here) and the channels you muted. */
  push: () => request<{ key: string | null; muted: string[] }>('GET', '/api/me/push'),
  savePush: (d: { endpoint: string; keys: { p256dh: string; auth: string }; scope: 'all' | 'mine'; language: string }) =>
    request<unknown>('PUT', '/api/me/push', d),
  dropPush: (endpoint: string) => request<unknown>('DELETE', '/api/me/push', { endpoint }),
  mutePush: (channel: string, muted: boolean) =>
    request<{ muted: string[] }>('PUT', '/api/me/push/muted', { channel, muted }),
  markRead: (channels: ReadMarks) => request<{ read: ReadMarks }>('POST', '/api/me/read', { channels }),
  channel: (ch: string) => request<Channel>('GET', `/api/channels/${enc(ch)}`),
  createChannel: (name: string, topic: string, description: string) =>
    request<Channel>('POST', '/api/channels', { name, topic, description }),
  changeChannel: (ch: string, revision: string, change: ChannelChange) =>
    request<Channel & { changed: boolean }>('PATCH', `/api/channels/${enc(ch)}`, { revision, ...change }),
  recent: (before?: string, limit = 50) =>
    request<RecentList>('GET', `/api/posts?limit=${limit}${before ? `&before=${enc(before)}` : ''}`),
  newest: (ch: string, before?: number, limit = 50) =>
    request<PostList>(
      'GET',
      `/api/channels/${enc(ch)}/posts?limit=${limit}${before ? `&before=${before}` : ''}`,
    ),
  after: (ch: string, after: number) =>
    request<PostList>('GET', `/api/channels/${enc(ch)}/posts?after=${after}&limit=200`),
  post: (id: string) => request<Post>('GET', `/api/posts/${enc(id)}`),
  editPost: (id: string, e: PostEdit) => request<Post>('PATCH', `/api/posts/${enc(id)}`, e),
  versions: (id: string) => request<{ id: string; versions: PostVersion[] }>('GET', `/api/posts/${enc(id)}/versions`),
  /** The conversation a post is part of: its first post and every reply, oldest first. */
  conversation: (id: string) =>
    request<{ root: string; posts: Post[]; truncated: boolean }>('GET', `/api/posts/${enc(id)}/conversation`),
  deletePost: (id: string, history: 'keep' | 'erase') =>
    request<Post>('DELETE', `/api/posts/${enc(id)}`, { history }),
  removeAttachment: (id: string, path: string) =>
    request<Post>('DELETE', `/api/posts/${enc(id)}/attachments`, { path }),
  movePost: (id: string, to: string) => request<MoveResult>('POST', `/api/posts/${enc(id)}/move`, { to }),
  publish: (ch: string, p: Record<string, unknown>) =>
    request<{ id: string; seq: number }>('POST', `/api/channels/${enc(ch)}/posts`, p),
  newDraft: (ch: string) => request<{ id: string }>('POST', `/api/channels/${enc(ch)}/drafts`),
  draft: (id: string) => request<Draft>('GET', `/api/drafts/${enc(id)}`),
  discardDraft: (id: string) => request<unknown>('DELETE', `/api/drafts/${enc(id)}`),
  removeFile: (id: string, name: string) =>
    request<unknown>('DELETE', `/api/drafts/${enc(id)}/files/${enc(name)}`),
  documents: (q: DocQuery) => {
    const params = new URLSearchParams()
    for (const [k, v] of Object.entries(q)) if (v) params.set(k, v)
    return request<DocList>('GET', `/api/documents?${params}`)
  },
  document: (path: string) => request<Doc>('GET', `/api/documents/${encodePath(path)}`),
  search: (q: string, channel?: string) => {
    const params = new URLSearchParams({ q })
    if (channel) params.set('channel', channel)
    return request<SearchList>('GET', `/api/search?${params}`)
  },
  note: (path: string) => request<Note>('GET', `/api/notes/${encodePath(path)}`),
  /** `wiki`: links resolved as a wiki page's are (D26). */
  render: (markdown: string, channel: string, wiki = false) =>
    request<{ html: string }>('POST', '/api/render', { markdown, channel, wiki }),
  wiki: (ch: string) => request<WikiList>('GET', `/api/channels/${enc(ch)}/wiki`),
  wikiPage: (ch: string, page: string) => request<WikiPage>('GET', wikiUrl(ch, page)),
  /** `revision: null` makes a new page. */
  savePage: (ch: string, page: string, text: string, revision: string | null) =>
    request<WikiPage>('PUT', wikiUrl(ch, page), { text, revision }),
  retitlePage: (ch: string, page: string, to: string, revision: string) =>
    request<WikiPage>('POST', wikiUrl(ch, page, '/retitle'), { to, revision }),
  deletePage: (ch: string, page: string, revision: string, history: 'keep' | 'erase') =>
    request<{ deleted: boolean; kept: boolean }>('DELETE', wikiUrl(ch, page), { revision, history }),
  pageHistory: (ch: string, page: string) => request<WikiHistory>('GET', wikiUrl(ch, page, '/versions')),
  pageVersion: (ch: string, page: string, n: number) =>
    request<{ version: number; text: string; html: string }>('GET', wikiUrl(ch, page, `/versions/${n}`)),
  pageLinks: (ch: string, page: string) =>
    request<{ linked_from: string[] }>('GET', wikiUrl(ch, page, '/links')),
  scratchpad: (ch: string) =>
    request<{ scratchpads: Scratchpad[] }>('GET', `/api/channels/${enc(ch)}/scratchpad`),
  allScratchpads: () => request<{ scratchpads: ChannelPad[] }>('GET', '/api/scratchpads'),
  putEntry: (ch: string, heading: string, text: string, expected: string | null | undefined) =>
    request<{ text: string; changed: boolean }>('PUT', `/api/channels/${enc(ch)}/scratchpad`, {
      heading,
      text,
      ...(expected === undefined ? {} : { expected }),
    }),
  deleteEntry: (ch: string, heading: string, expected: string, history: 'keep' | 'erase') =>
    request<unknown>('DELETE', `/api/channels/${enc(ch)}/scratchpad`, { heading, expected, history }),
  eraseRemovedEntry: (ch: string, id: string) =>
    request<unknown>('DELETE', `/api/channels/${enc(ch)}/scratchpad/removed/${enc(id)}`),
}
