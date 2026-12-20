// Flagged posts (D32): what each participant has dog-eared for themselves, newest flag first.
// Yours by default; everyone's grouped by participant, without counts: a flag is a note to
// oneself, never a backlog owed (C5, C15, C24).
import { useState } from 'react'
import type { FlagList, Post as PostT } from './api'
import { Author, Post, type PostContext } from './Post'
import { t } from './i18n'

const WHOSE = 'sideband.flags-whose'

export function FlagsView({ lists, ctx }: { lists: FlagList[] | null; ctx: PostContext }) {
  const [everyone, setEveryone] = useState(() => localStorage.getItem(WHOSE) === 'all')
  const onEveryone = (all: boolean) => {
    setEveryone(all)
    if (all) localStorage.setItem(WHOSE, 'all')
    else localStorage.removeItem(WHOSE)
  }
  const mine = lists?.find((l) => l.handle === ctx.me)
  const shown = everyone
    ? (lists ?? []).filter((l) => l.posts.length > 0).sort((a, b) => (a.handle === ctx.me ? -1 : b.handle === ctx.me ? 1 : 0))
    : mine
      ? [mine]
      : []
  return (
    <div className="reader flags">
      <header>
        <div className="layout-choice flag-scope" role="group" aria-label={t('Whose flags')}>
          <button className="quiet" aria-pressed={!everyone} onClick={() => onEveryone(false)}>
            {t('Mine')}
            {(mine?.posts.length ?? 0) > 0 && <span className="count"> {mine!.posts.length}</span>}
          </button>
          <button className="quiet" aria-pressed={everyone} onClick={() => onEveryone(true)}>
            {t('Everyone’s')}
          </button>
        </div>
      </header>
      {lists === null && <p className="hint">{t('Loading…')}</p>}
      {lists !== null && !everyone && (mine?.posts.length ?? 0) === 0 && (
        <p className="hint">{t('Nothing flagged. Flag a post to keep it here until you take the flag away.')}</p>
      )}
      {lists !== null && everyone && shown.length === 0 && <p className="hint">{t('Nobody has flagged a post.')}</p>}
      {shown.map((l) => (
        <section key={l.handle} className="flag-list">
          {everyone && (
            <h3>
              <Author handle={l.handle} kind={l.kind} onOpen={() => ctx.open.profile(l.handle)} />
            </h3>
          )}
          {l.posts.map((p) =>
            'missing' in p ? (
              <p key={p.id} className="hint">
                {t('A post no longer in the vault.')}{' '}
                {l.handle === ctx.me && ctx.flag && (
                  <button className="quiet" onClick={() => ctx.flag!({ id: p.id } as PostT, false)}>
                    {t('Remove flag')}
                  </button>
                )}
              </p>
            ) : (
              <Post key={p.id} p={p} ctx={ctx} />
            ),
          )}
        </section>
      ))}
    </div>
  )
}
