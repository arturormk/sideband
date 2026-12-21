// The phone layout's own parts: the bar of tabs at the foot of the screen, and the sheet with
// what can be done to a post.
import { useEffect, useRef } from 'react'
import type { Post } from './api'
import { Icon, type IconName } from './Icons'
import { t } from './i18n'

export type MobileTab = 'channels' | 'recent' | 'search' | 'flagged'

export function TabBar({ active, hasNew, onSelect }: { active: MobileTab; hasNew: boolean; onSelect: (k: MobileTab) => void }) {
  const tabs: { key: MobileTab; icon: IconName; label: string }[] = [
    { key: 'channels', icon: 'list', label: t('Channels') },
    { key: 'recent', icon: 'history', label: t('Recent') },
    { key: 'search', icon: 'search', label: t('Search') },
    { key: 'flagged', icon: 'flag', label: t('Flagged') },
  ]
  return (
    <nav className="tab-bar" aria-label={t('Main views')}>
      {tabs.map((x) => (
        <button key={x.key} aria-current={x.key === active ? 'page' : undefined} onClick={() => onSelect(x.key)}>
          <span className="tab-icon">
            <Icon name={x.icon} />
            {x.key === 'channels' && hasNew && <span className="new-dot" role="img" aria-label={t('New posts')} />}
          </span>
          {x.label}
        </button>
      ))}
    </nav>
  )
}

export interface Action {
  icon: IconName
  label: string
  danger?: boolean
  run: () => void
}

/** A sheet from the foot of the screen; `onClose` gets the action chosen, to do once closed. */
export function ActionSheet({ post, actions, onClose }: { post: Post; actions: Action[]; onClose: (then?: () => void) => void }) {
  const box = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    const d = box.current
    if (d && !d.open) d.showModal()
  }, [])
  return (
    <dialog
      ref={box}
      className="sheet"
      aria-label={t('Post {seq} in {channel}', { seq: post.seq, channel: post.channel })}
      onCancel={(e) => {
        e.preventDefault()
        onClose()
      }}
      onClick={(e) => e.target === box.current && onClose()}
    >
      <div className="sheet-body">
        <p className="hint">{t('Post {seq} in {channel}', { seq: post.seq, channel: post.channel })}</p>
        {actions.map((a) => (
          <button key={a.label} className={a.danger ? 'quiet danger' : 'quiet'} onClick={() => onClose(a.run)}>
            <Icon name={a.icon} />
            {a.label}
          </button>
        ))}
        <button className="quiet sheet-cancel" onClick={() => onClose()}>
          {t('Cancel')}
        </button>
      </div>
    </dialog>
  )
}
