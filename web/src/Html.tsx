// HTML the server rendered from Markdown and sanitised (D12). Links into the vault open in
// the side pane instead of leaving the page.
import type { MouseEvent } from 'react'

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
  const click = (e: MouseEvent<HTMLDivElement>) => {
    if (e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return
    const a = (e.target as HTMLElement).closest('a')
    const href = a?.getAttribute('href')
    if (!a || !href) return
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
    <div className={`prose ${className ?? ''}`} onClick={click} dangerouslySetInnerHTML={{ __html: html }} />
  )
}
