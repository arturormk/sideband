// The client's few routes: /login, /recent, /search?q=…, /c/<channel>, /c/<channel>/documents,
// /vault/<path of a note>.
import { useEffect, useState } from 'react'

export type Route =
  | { page: 'login'; next: string; error: boolean }
  | { page: 'recent' }
  | { page: 'search'; q: string; channel: string }
  | { page: 'channel'; channel: string; documents: boolean }
  | { page: 'vault'; path: string }
  | { page: 'home' }

export function parse(loc: Location = window.location): Route {
  const p = loc.pathname
  const q = new URLSearchParams(loc.search)
  if (p === '/login') {
    return { page: 'login', next: localPath(q.get('next')), error: q.get('error') !== null }
  }
  if (p === '/recent') return { page: 'recent' }
  if (p === '/search') return { page: 'search', q: q.get('q') ?? '', channel: q.get('channel') ?? '' }
  if (p.startsWith('/c/') && p.length > 3) {
    const [name, view] = p.slice(3).split('/')
    return { page: 'channel', channel: decodeURIComponent(name), documents: view === 'documents' }
  }
  if (p.startsWith('/vault/') && p.length > 7) {
    return { page: 'vault', path: p.slice(7).split('/').map(decodeURIComponent).join('/') }
  }
  return { page: 'home' }
}

/** Only paths on this site, as the server's login endpoint also insists. */
export function localPath(next: string | null): string {
  return next && next.startsWith('/') && !next.startsWith('//') && !next.startsWith('/\\') ? next : '/'
}

export const channelUrl = (name: string) => `/c/${encodeURIComponent(name)}`

export function searchUrl(q: string, channel = ''): string {
  const p = new URLSearchParams()
  if (q) p.set('q', q)
  if (channel) p.set('channel', channel)
  const s = p.toString()
  return s ? `/search?${s}` : '/search'
}

export function go(url: string, replace = false) {
  if (url === window.location.pathname + window.location.search) return
  if (replace) history.replaceState(null, '', url)
  else history.pushState(null, '', url)
  window.dispatchEvent(new PopStateEvent('popstate'))
}

export function useRoute(): Route {
  const [r, setR] = useState(parse)
  useEffect(() => {
    const f = () => setR(parse())
    window.addEventListener('popstate', f)
    return () => window.removeEventListener('popstate', f)
  }, [])
  return r
}
