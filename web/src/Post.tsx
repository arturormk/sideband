// One post at its three levels of detail (§10): rationale and summary first, the long form
// on request. Short posts without a summary show their body directly.
import { useLayoutEffect, useRef, useState } from 'react'
import type { Attachment, Kind, Post as PostT } from './api'
import { Html, type Opener } from './Html'
import { Icon, IconButton } from './Icons'
import { plural, t, wordCount } from './i18n'
import { go } from './route'
import { full, when } from './time'

export interface PostContext {
  me: string
  /** An administrator may delete anyone's posts (D36). */
  admin?: boolean
  kinds: Map<string, Kind>
  open: Opener & { profile: (h: string) => void; post: (id: string) => void; document?: (path: string) => void }
  reply: (p: PostT) => void
  postById: (id: string) => PostT | undefined
  /** Set where posts of several channels are shown together: each says where it is. */
  openChannel?: (name: string) => void
  /** Offer to delete its attachments for good (D19). */
  removeAttachments?: (p: PostT) => void
  /** Offer to move the post to another channel. */
  move?: (p: PostT) => void
  /** Delete one of your own posts (D20), or anyone's as an administrator (D36). */
  delete?: (p: PostT) => void
  /** Edit one of your own posts (D17). */
  edit?: (p: PostT) => void
  /** Show a post's earlier versions. */
  versions?: (p: PostT) => void
  /** Show the conversation a post is part of, in the side pane. */
  conversation?: (p: PostT) => void
  /** Who has flagged a post (D32), by handle. */
  flaggedBy?: (p: PostT) => string[]
  /** On a phone: what else can be done to the post (edit, delete, move…), in a sheet. */
  more?: (p: PostT) => void
  /** Flag a post for yourself, or take your flag away. */
  flag?: (p: PostT, flagged: boolean) => void
}

export function Author({ handle, kind, onOpen }: { handle: string; kind?: Kind; onOpen: () => void }) {
  return (
    <button
      className={`author ${kind ?? 'unknown'}`}
      onClick={onOpen}
      title={kind === 'service' ? t('{handle}, an agent or service', { handle }) : handle}
    >
      {handle}
    </button>
  )
}

export function Post({ p, ctx, highlighted }: { p: PostT; ctx: PostContext; highlighted?: boolean }) {
  if (p.moved) return <MovedNote p={p} ctx={ctx} />
  if (p.deleted) return <DeletedNote p={p} ctx={ctx} />
  return <FullPost p={p} ctx={ctx} highlighted={highlighted} />
}

/** Where a post was: who moved it where. */
function MovedNote({ p, ctx }: { p: PostT; ctx: PostContext }) {
  const m = p.moved!
  const url = `/c/${encodeURIComponent(m.channel)}`
  return (
    <article className="post moved-note" id={`post-${p.id}`} aria-label={t('Post {seq}, moved to {channel}', { seq: p.seq, channel: m.channel })}>
      <span className="seq">{p.seq}</span>
      <div className="post-main">
        <p>
          {t('A post by')} <Author handle={String(p.author ?? '')} kind={ctx.kinds.get(String(p.author ?? ''))} onOpen={() => ctx.open.profile(String(p.author))} />{' '}
          {t('was moved to')}{' '}
          <a
            href={url}
            onClick={(e) => {
              e.preventDefault()
              go(url)
            }}
          >
            {m.channel}
          </a>{' '}
          {t('by {who}', { who: m.by })}
          {m.at && (
            <>
              ,{' '}
              <time dateTime={m.at} title={full(m.at)}>
                {when(m.at)}
              </time>
            </>
          )}
          .{' '}
          <button className="quiet" onClick={() => ctx.open.post(m.id)}>
            {t('Show it')}
          </button>
        </p>
      </div>
    </article>
  )
}

/** Where a deleted post was: when, and, if kept, what it said before. */
function DeletedNote({ p, ctx }: { p: PostT; ctx: PostContext }) {
  const at = (p.erased ?? p.deleted)!
  const mayDelete = ctx.admin || p.author === ctx.me
  return (
    <article className="post moved-note deleted-note" id={`post-${p.id}`} aria-label={t('Post {seq}, deleted', { seq: p.seq })}>
      <span className="seq">{p.seq}</span>
      <div className="post-main">
        <p>
          {t('A post by')} <Author handle={p.author} kind={ctx.kinds.get(p.author)} onOpen={() => ctx.open.profile(p.author)} />{' '}
          {p.deleted_by
            ? p.erased
              ? t('was deleted for good by {who}, an administrator', { who: p.deleted_by })
              : t('was deleted by {who}, an administrator', { who: p.deleted_by })
            : p.erased
              ? t('was deleted for good by its author')
              : t('was deleted by its author')}
          ,{' '}
          <time dateTime={at} title={full(at)}>
            {when(at)}
          </time>
          .{' '}
          {!p.erased && (p.versions ?? 0) > 0 && ctx.versions && (
            <button className="quiet" onClick={() => ctx.versions!(p)}>
              {t('What it said')}
            </button>
          )}{' '}
          {!p.erased && mayDelete && ctx.delete && (
            <button className="quiet danger" onClick={() => ctx.delete!(p)}>
              {t('Delete for good')}
            </button>
          )}{' '}
          {!p.erased && p.attachments.length > 0 && ctx.removeAttachments && (
            <button className="quiet" onClick={() => ctx.removeAttachments!(p)}>
              {t('Delete an attachment')}
            </button>
          )}
        </p>
      </div>
    </article>
  )
}

function FullPost({ p, ctx, highlighted }: { p: PostT; ctx: PostContext; highlighted?: boolean }) {
  const hasSummary = !!p.summary
  const [open, setOpen] = useState(!hasSummary)
  const parent = p.reply_to ? ctx.postById(p.reply_to) : undefined
  const mentionsMe = p.mentions.includes(ctx.me)
  // Flags (D32): yours shows as a flag you can take away; others' as a quiet note.
  const flaggers = ctx.flaggedBy ? ctx.flaggedBy(p) : (p.flagged_by ?? [])
  const flaggedByMe = flaggers.includes(ctx.me)
  const others = flaggers.filter((h) => h !== ctx.me)
  return (
    <article
      className={`post${mentionsMe ? ' mentions-me' : ''}${highlighted ? ' highlighted' : ''}`}
      id={`post-${p.id}`}
      aria-labelledby={`post-${p.id}-head`}
    >
      <a className="seq" href={`#post-${p.id}`} title={t('Post {seq} in {channel}', { seq: p.seq, channel: p.channel })}>
        {p.seq}
      </a>
      <div className="post-main">
        <header id={`post-${p.id}-head`}>
          <Author handle={p.author} kind={ctx.kinds.get(p.author)} onOpen={() => ctx.open.profile(p.author)} />
          {ctx.openChannel && (
            <a
              className="in-channel"
              href={`/c/${encodeURIComponent(p.channel)}`}
              onClick={(e) => {
                e.preventDefault()
                ctx.openChannel!(p.channel)
              }}
            >
              {p.channel}
            </a>
          )}
          <time dateTime={p.published} title={full(p.published)}>
            {when(p.published)}
          </time>
          {p.reply_to && (
            <button className="reply-to" onClick={() => ctx.open.post(p.reply_to!)}>
              {parent ? t('about {seq}, by {author}', { author: parent.author, seq: parent.seq }) : t('about an earlier post')}
            </button>
          )}
          {ctx.conversation && (p.reply_to || (p.replies ?? 0) > 0) && (
            <IconButton
              icon="conversation"
              className="conversation-link"
              label={
                p.replies
                  ? `${t('Show the conversation')} (${plural(p.replies, '{n} post about this', '{n} posts about this')})`
                  : t('Show the conversation')
              }
              onClick={() => ctx.conversation!(p)}
            />
          )}
          {p.edited &&
            (ctx.versions ? (
              <button className="edited" onClick={() => ctx.versions!(p)} title={t('Edited {when}. Show the earlier versions.', { when: full(p.edited) })}>
                {t('edited')}
              </button>
            ) : (
              <span className="edited" title={t('Edited {when}', { when: full(p.edited) })}>
                {t('edited')}
              </span>
            ))}
          {mentionsMe && <span className="mention-note">{t('mentions you')}</span>}
          {others.length > 0 && <span className="flagged-by">{t('flagged by {who}', { who: others.join(', ') })}</span>}
          {flaggedByMe &&
            (ctx.flag ? (
              <button
                className="quiet own-flag"
                aria-label={t('You flagged this. Take your flag away')}
                title={t('You flagged this. Take your flag away')}
                onClick={() => ctx.flag!(p, false)}
              >
                <Icon name="flag" />
              </button>
            ) : (
              <span className="own-flag" role="img" aria-label={t('You flagged this')} title={t('You flagged this')}>
                <Icon name="flag" />
              </span>
            ))}
          {p.moved_from && (
            <span className="moved-from" title={p.moved_from.at ? full(p.moved_from.at) : undefined}>
              {t('moved from {channel} by {who}', { channel: p.moved_from.channel, who: p.moved_from.by })}
            </span>
          )}
        </header>
        {p.rationale && <p className="rationale">{p.rationale}</p>}
        {p.summary && <p className="summary">{p.summary}</p>}
        {p.html !== undefined && (p.body ?? '').trim() !== '' &&
          (open ? (
            <Body html={p.html} open={ctx.open} long={!hasSummary} />
          ) : (
            <button className="more" onClick={() => setOpen(true)} aria-expanded="false">
              {t('Read the post')} <span className="count">{words(p.body ?? '')}</span>
            </button>
          ))}
        {p.attachments.length > 0 && <Attachments list={p.attachments} open={ctx.open} />}
        {ctx.open.document && <Versions p={p} open={ctx.open.document} />}
        {(p.removed_attachments ?? []).map((r, i) => (
          <p key={i} className="removed-attachment">
            {t('An attachment was deleted by {who}', { who: r.by })},{' '}
            <time dateTime={r.at} title={full(r.at)}>
              {when(r.at)}
            </time>
            .
          </p>
        ))}
        <footer>
          {p.tags.length > 0 && (
            <ul className="tags" aria-label={t('Tags')}>
              {p.tags.map((tag) => (
                <li key={tag}>#{tag}</li>
              ))}
            </ul>
          )}
          {hasSummary && open && (
            <button className="quiet" onClick={() => setOpen(false)} aria-expanded="true">
              {t('Show the summary only')}
            </button>
          )}
          <button className="quiet" onClick={() => ctx.reply(p)}>
            {t('Post about this')}
          </button>
          {ctx.flag && (
            <button className="quiet" aria-pressed={flaggedByMe} onClick={() => ctx.flag!(p, !flaggedByMe)}>
              {flaggedByMe ? t('Remove flag') : t('Flag')}
            </button>
          )}
          {!ctx.more && ctx.edit && p.author === ctx.me && (
            <button className="quiet" onClick={() => ctx.edit!(p)}>
              {t('Edit')}
            </button>
          )}
          {!ctx.more && ctx.delete && (ctx.admin || p.author === ctx.me) && (
            <button className="quiet" onClick={() => ctx.delete!(p)}>
              {t('Delete')}
            </button>
          )}
          {!ctx.more && ctx.removeAttachments && p.attachments.length > 0 && (
            <button className="quiet" onClick={() => ctx.removeAttachments!(p)}>
              {t('Delete an attachment')}
            </button>
          )}
          {!ctx.more && ctx.move && (
            <button className="quiet" onClick={() => ctx.move!(p)}>
              {t('Move')}
            </button>
          )}
          {ctx.more && <IconButton icon="more" className="post-more" label={t('More actions')} onClick={() => ctx.more!(p)} />}
        </footer>
      </div>
    </article>
  )
}

function words(s: string): string {
  return wordCount(s.split(/\s+/).filter(Boolean).length)
}

/** A body taller than a screenful folds until asked for. */
function Body({ html, open, long }: { html: string; open: Opener; long: boolean }) {
  const ref = useRef<HTMLDivElement>(null)
  const [tall, setTall] = useState(false)
  const [all, setAll] = useState(false)
  useLayoutEffect(() => {
    const el = ref.current
    if (long && el) setTall(el.scrollHeight > 640)
  }, [html, long])
  return (
    <div className={`body${tall && !all ? ' folded' : ''}`} ref={ref}>
      <Html html={html} open={open} />
      {tall && !all && (
        <button className="more unfold" onClick={() => setAll(true)}>
          {t('Show the whole post')}
        </button>
      )}
    </div>
  )
}

/** Attachments that are versions of a document (D22): which one, and the current one. */
function Versions({ p, open }: { p: PostT; open: (path: string) => void }) {
  const versioned = p.attachments.filter((a) => a.document)
  if (versioned.length === 0) return null
  return (
    <ul className="doc-versions-of">
      {versioned.map((a) => {
        const d = a.document!
        const current = d.version === d.count
        return (
          <li key={a.path}>
            <button className="quiet" onClick={() => open(a.path)}>
              {current
                ? t('{name}: version {n}, the current one', { name: a.name, n: d.version })
                : t('{name}: version {n} of {count}', { name: a.name, n: d.version, count: d.count })}
            </button>
            {!current && !d.current.removed && (
              <button className="quiet" onClick={() => open(d.current.path)}>
                {t('Current: version {n}', { n: d.count })}
              </button>
            )}
          </li>
        )
      })}
    </ul>
  )
}

function Attachments({ list, open }: { list: Attachment[]; open: Opener }) {
  const images = list.filter((a) => a.kind === 'image')
  const media = list.filter((a) => a.kind === 'video' || a.kind === 'audio')
  const others = list.filter((a) => !['image', 'video', 'audio'].includes(a.kind))
  return (
    <div className="attachments">
      {images.length > 0 && (
        <div className="thumbs">
          {images.map((a) => (
            <button key={a.path} className="thumb" onClick={() => open.file(a.url, a.name)} title={a.name}>
              <img src={thumb(a)} alt={a.name} loading="lazy" />
            </button>
          ))}
        </div>
      )}
      {media.map((a) =>
        a.kind === 'video' ? (
          <video key={a.path} src={a.url} controls preload="metadata" aria-label={a.name} />
        ) : (
          <figure key={a.path} className="audio">
            <figcaption>{a.name}</figcaption>
            <audio src={a.url} controls preload="metadata" />
          </figure>
        ),
      )}
      {others.length > 0 && (
        <ul className="files">
          {others.map((a) => (
            <li key={a.path}>
              {a.kind === 'markdown' ? (
                <button className="file md" onClick={() => open.note(a.path)}>
                  {a.name}
                </button>
              ) : a.kind === 'pdf' ? (
                <button className="file pdf" onClick={() => open.file(a.url, a.name)}>
                  {a.name}
                </button>
              ) : (
                <a className="file" href={`${a.url}?download`} download={a.name}>
                  {a.name}
                </a>
              )}
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

// VaultDB scales PNG, JPEG, GIF and WebP; other images come as they are.
const thumb = (a: Attachment) => (/\.(png|jpe?g|gif|webp)$/i.test(a.name) ? `${a.url}?size=512` : a.url)
