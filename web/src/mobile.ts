// The phone layout: when it applies, and the phone's Back button. On a phone the side pane, the
// full editor and the action sheet cover the screen, so each is an entry in the browser's
// history: Back (the button, or the edge swipe) closes what is on top, as in an app. On wider
// screens none of this is used.
import { useCallback, useEffect, useState, useSyncExternalStore } from 'react'
import type { ItemView } from './Pane'
import type { TabKey } from './PaneTabs'

// A narrow window, or a phone held sideways. (Not merely a low window: on a tablet, the
// on-screen keyboard makes one.)
const phone = matchMedia('(max-width: 760px), (max-width: 950px) and (max-height: 500px) and (pointer: coarse)')

export const isMobile = () => phone.matches

export function useMobile(): boolean {
  return useSyncExternalStore((f) => {
    phone.addEventListener('change', f)
    return () => phone.removeEventListener('change', f)
  }, isMobile)
}

/** What the side pane shows; `depth` counts the entries since the page under it. */
export interface PaneEntry {
  depth: number
  tab: TabKey
  item?: ItemView
  wiki?: { channel: string; page: string }
}

export interface Entry {
  /** Reached from another page of the client: going back stays in it. */
  inApp?: boolean
  pane?: PaneEntry
  /** What covers the page: the full editor, the action sheet. */
  over?: string
}

export const entry = (): Entry => (history.state as Entry | null) ?? {}

/** Go back `n` entries, then do `then`: popstate comes later, and what it would undo waits. */
export function back(n: number, then?: () => void) {
  if (then) window.addEventListener('popstate', then, { once: true })
  history.go(-n)
}

export function pushOver(name: string) {
  history.pushState({ ...entry(), over: name }, '')
}

/** Something that covers the screen while open; on a phone, Back closes it. */
export function useOverlay(name: string) {
  const [open, setOpen] = useState(false)
  useEffect(() => {
    const f = () => {
      if (isMobile() && entry().over !== name) setOpen(false)
    }
    window.addEventListener('popstate', f)
    return () => window.removeEventListener('popstate', f)
  }, [name])
  const show = useCallback(() => {
    if (isMobile()) pushOver(name)
    setOpen(true)
  }, [name])
  const hide = useCallback(
    (then?: () => void) => {
      setOpen(false)
      if (isMobile() && entry().over === name) back(1, then)
      else then?.()
    },
    [name],
  )
  return { open, show, hide }
}
