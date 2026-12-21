// The side pane's tabs: the channel's scratchpad, about the channel, its wiki, and whatever was opened
// last. Each tab has an icon and its words; when the words don't all fit, only the icons show
// (the words stay as each tab's name and tooltip). With the pane closed, the same tabs stand
// in a narrow strip at the right edge, as icons, to open it again.
import { useLayoutEffect, useRef, useState, type KeyboardEvent } from 'react'
import { Icon, IconButton, type IconName } from './Icons'
import { t } from './i18n'

export type TabKey = 'scratchpad' | 'channel' | 'wiki' | 'item'
export type Tab = { key: TabKey; label: string; icon: IconName }

export const tabId = (k: TabKey) => `pane-tab-${k}`
export const panelId = (k: TabKey) => `pane-panel-${k}`

/** Arrow keys, Home and End move between tabs (and select them). */
function onArrows(e: KeyboardEvent<HTMLElement>, tabs: Tab[], active: TabKey, select: (k: TabKey) => void) {
  const i = tabs.findIndex((x) => x.key === active)
  let j: number
  if (e.key === 'ArrowRight' || e.key === 'ArrowDown') j = (i + 1) % tabs.length
  else if (e.key === 'ArrowLeft' || e.key === 'ArrowUp') j = (i - 1 + tabs.length) % tabs.length
  else if (e.key === 'Home') j = 0
  else if (e.key === 'End') j = tabs.length - 1
  else return
  e.preventDefault()
  select(tabs[j].key)
  document.getElementById(tabId(tabs[j].key))?.focus()
}

export function PaneTabs({
  tabs,
  active,
  onSelect,
  closeItem,
  onClose,
  onBack,
}: {
  tabs: Tab[]
  active: TabKey
  onSelect: (k: TabKey) => void
  /** The label of the button that closes the third tab; none when there is no third tab. */
  closeItem: { label: string; onClick: () => void } | null
  onClose: () => void
  /** On a phone the pane is a screen of its own: a Back arrow before the tabs closes it. */
  onBack?: () => void
}) {
  const head = useRef<HTMLDivElement>(null)
  const measure = useRef<HTMLDivElement>(null)
  const [compact, setCompact] = useState(false)

  // The tabs with their words, laid out unseen: compact when they need more room than there is.
  useLayoutEffect(() => {
    const h = head.current
    const m = measure.current
    if (!h || !m) return
    const check = () => setCompact(m.scrollWidth > h.clientWidth)
    check()
    const ro = new ResizeObserver(check)
    ro.observe(h)
    ro.observe(m)
    return () => ro.disconnect()
  }, [])

  const tab = (x: Tab, measuring = false) => (
    <span className={`pane-tab${x.key === active ? ' active' : ''}`} key={x.key}>
      <button
        role={measuring ? undefined : 'tab'}
        id={measuring ? undefined : tabId(x.key)}
        aria-selected={measuring ? undefined : x.key === active}
        aria-controls={measuring ? undefined : panelId(x.key)}
        aria-label={compact && !measuring ? x.label : undefined}
        title={compact && !measuring ? x.label : undefined}
        tabIndex={measuring ? -1 : x.key === active ? 0 : -1}
        onClick={() => onSelect(x.key)}
      >
        <Icon name={x.icon} />
        {(measuring || !compact) && <span className="tab-label">{x.label}</span>}
      </button>
      {x.key === 'item' && closeItem && (
        <IconButton
          icon="close"
          label={closeItem.label}
          className="tab-close"
          tabIndex={measuring ? -1 : undefined}
          onClick={closeItem.onClick}
        />
      )}
    </span>
  )

  return (
    <header className={`pane-head${compact ? ' compact' : ''}`} ref={head}>
      {onBack && <IconButton icon="back" label={t('Back')} className="up" onClick={onBack} />}
      <div className="pane-tabs" role="tablist" aria-label={t('Side pane')} onKeyDown={(e) => onArrows(e, tabs, active, onSelect)}>
        {tabs.map((x) => tab(x))}
      </div>
      {!onBack && <IconButton icon="pane-close" label={t('Close the side pane')} className="close" onClick={onClose} />}
      <div className="pane-head measure" ref={measure} aria-hidden="true">
        <div className="pane-tabs">{tabs.map((x) => tab(x, true))}</div>
        <IconButton icon="pane-close" label="" className="close" tabIndex={-1} />
      </div>
    </header>
  )
}

/** The pane closed: its tabs as icons down the right edge; any of them opens it again. */
export function PaneStrip({ tabs, onOpen }: { tabs: Tab[]; onOpen: (k: TabKey) => void }) {
  return (
    <nav className="pane-strip" aria-label={t('Side pane')}>
      {tabs.map((x) => (
        <IconButton key={x.key} icon={x.icon} label={x.label} onClick={() => onOpen(x.key)} />
      ))}
    </nav>
  )
}
