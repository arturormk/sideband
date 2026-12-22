// The client's few routes: /login (with ?step=… for multi-factor authentication), /recent, /search?q=…, /c/<channel>, /c/<channel>/documents,
// /vault/<path of a note>, /p/<post id> (from a notification: leads to the post in its channel).
import { useEffect, useState } from 'react'
import { entry } from './mobile'

/**
 * The steps of signing in, as the server's login endpoint redirects to them (LoginProxy's
 * PROTOCOL.md, "Multi-factor authentication"): the password, a code from the authenticator app,
 * setting one up, the recovery codes once it is set up, and a setup link from an administrator
 * (`/login#invitation=<token>`: in the fragment, so that the token never reaches a server log).
 */
export type LoginStep = 'password' | 'code' | 'enroll' | 'recovery-codes' | 'invitation'
const STEPS: readonly LoginStep[] = ['code', 'enroll', 'recovery-codes', 'invitation']

/** Why the last attempt failed: `1` (username and password), `code`, `expired`, `closed`, `invitation`. */
export type LoginError = '1' | 'code' | 'expired' | 'closed' | 'invitation'
const ERRORS: readonly LoginError[] = ['1', 'code', 'expired', 'closed', 'invitation']

export type Route =
  | { page: 'login'; next: string; step: LoginStep; error: LoginError | null; invitation: string }
  | { page: 'recent' }
  | { page: 'search'; q: string; channel: string }
  | { page: 'channel'; channel: string; documents: boolean }
  | { page: 'vault'; path: string }
  | { page: 'post'; id: string }
  | { page: 'home' }

export function parse(loc: Location = window.location): Route {
  const p = loc.pathname
  const q = new URLSearchParams(loc.search)
  if (p === '/login') {
    const invitation = new URLSearchParams(loc.hash.slice(1)).get('invitation') ?? ''
    const s = q.get('step') as LoginStep | null
    const step: LoginStep = invitation ? 'invitation' : s && STEPS.includes(s) ? s : 'password'
    const e = q.get('error')
    const error = e === null ? null : ERRORS.includes(e as LoginError) ? (e as LoginError) : '1'
    return { page: 'login', next: localPath(q.get('next')), step, error, invitation }
  }
  if (p === '/recent') return { page: 'recent' }
  if (p === '/search') return { page: 'search', q: q.get('q') ?? '', channel: q.get('channel') ?? '' }
  if (p.startsWith('/c/') && p.length > 3) {
    const [name, view] = p.slice(3).split('/')
    return { page: 'channel', channel: decodeURIComponent(name), documents: view === 'documents' }
  }
  if (p.startsWith('/p/') && p.length > 3) return { page: 'post', id: decodeURIComponent(p.slice(3)) }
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
  // On a phone, what covers the page is a history entry of its own (mobile.ts): going to the
  // page under it is going somewhere.
  const now = entry()
  if (url === window.location.pathname + window.location.search && !now.pane && !now.over) return
  if (replace) history.replaceState({ inApp: !!(now.inApp || now.pane) }, '', url)
  else history.pushState({ inApp: true }, '', url)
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
