// HTML the server rendered from Markdown and sanitised (D12). Links into the vault open in
// the side pane instead of leaving the page; images, in the viewer that fills the window;
// links to other sites, in a tab of their own.
import { useEffect, useRef, type KeyboardEvent, type MouseEvent } from 'react'
import { showImage } from './ImageViewer'

export interface Opener {
  note: (path: string) => void
  file: (url: string, name: string) => void
  /** A wiki page not written yet (`<a class="missing">`, D26): offer to make it. */
  missing?: (path: string) => void
}

export function vaultPathOf(href: string): string | null {
  if (!href.startsWith('/vault/')) return null
  try {
    return href.slice(7).split('/').map(decodeURIComponent).join('/')
  } catch {
    return null
  }
}

export function Html({ html, open, className }: { html: string; open: Opener; className?: string }) {
  const box = useRef<HTMLDivElement>(null)
  // Images are reached and opened from the keyboard too; one inside a link is the link's.
  useEffect(() => {
    for (const i of box.current?.querySelectorAll('img') ?? []) {
      if (i.closest('a')) continue
      i.tabIndex = 0
      i.setAttribute('role', 'button')
    }
    // The server gives every link its `rel` (noopener, noreferrer); here, where our own
    // origin is known, those that leave it get a new tab. `mailto:` and `#…` don't.
    for (const a of box.current?.querySelectorAll<HTMLAnchorElement>('a[href]') ?? []) {
      if (/^https?:$/.test(a.protocol) && a.origin !== location.origin) a.target = '_blank'
    }
  }, [html])
  const view = (e: MouseEvent | KeyboardEvent) => {
    const i = e.target
    if (!(i instanceof HTMLImageElement) || i.closest('a')) return
    e.preventDefault()
    showImage(i.getAttribute('src') ?? '', i.alt)
  }
  const click = (e: MouseEvent<HTMLDivElement>) => {
    if (e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return
    const a = (e.target as HTMLElement).closest('a')
    const href = a?.getAttribute('href')
    if (!a) return view(e)
    if (!href) return
    if (a.classList.contains('missing')) {
      // A wiki page not written yet: made where a wiki shows this, nothing elsewhere.
      e.preventDefault()
      const p = vaultPathOf(href.split('#')[0])
      if (p) open.missing?.(p)
      return
    }
    const note = vaultPathOf(href.split('#')[0])
    if (note) {
      e.preventDefault()
      open.note(note)
    } else if (href.startsWith('/files/') && !a.classList.contains('embed')) {
      e.preventDefault()
      open.file(href, a.textContent || href.split('/').pop() || '')
    }
  }
  return (
    <div
      ref={box}
      className={`prose ${className ?? ''}`}
      onClick={click}
      onKeyDown={(e) => (e.key === 'Enter' || e.key === ' ') && view(e)}
      dangerouslySetInnerHTML={{ __html: html }}
    />
  )
}
