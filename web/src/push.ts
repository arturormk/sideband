// Push notifications on this device (D35): turning them on and off, and keeping the server's
// record of the device fresh. The service worker (public/assets/sw.js) shows them.
import { api, type Me } from './api'
import { language } from './i18n'

export type Scope = 'all' | 'mine'

/** Who turned them on in this browser, and for what. */
interface Kept {
  user: string
  scope: Scope
}
const KEY = 'sideband.push'
const WORKER = '/assets/sw.js'
const DAY_MS = 24 * 3600_000

export type Support = 'yes' | 'install' | 'blocked' | 'no'

/** Whether this browser can. On an iPhone or iPad only once Sideband is on the Home Screen. */
export function support(): Support {
  if ('serviceWorker' in navigator && 'PushManager' in window && 'Notification' in window)
    return Notification.permission === 'denied' ? 'blocked' : 'yes'
  const ios = /iPhone|iPad|iPod/.test(navigator.userAgent) || (/Macintosh/.test(navigator.userAgent) && navigator.maxTouchPoints > 1)
  return ios && !matchMedia('(display-mode: standalone)').matches ? 'install' : 'no'
}

function kept(): Kept | null {
  try {
    const k = JSON.parse(localStorage.getItem(KEY) ?? 'null')
    return k && typeof k.user === 'string' ? { user: k.user, scope: k.scope === 'mine' ? 'mine' : 'all' } : null
  } catch {
    return null
  }
}

function keep(k: Kept | null) {
  try {
    if (k) localStorage.setItem(KEY, JSON.stringify(k))
    else localStorage.removeItem(KEY)
  } catch {
    // private browsing: they last as long as the server remembers the device
  }
}

/** What this participant gets on this device; null: nothing. */
export function scopeHere(user: string): Scope | null {
  const k = kept()
  return k?.user === user && support() === 'yes' && Notification.permission === 'granted' ? k.scope : null
}

const bytes = (b64: string) =>
  Uint8Array.from(atob(b64.replace(/-/g, '+').replace(/_/g, '/')), (c) => c.charCodeAt(0))

const same = (a: ArrayBuffer | null | undefined, b: Uint8Array) => {
  if (!a) return false
  const x = new Uint8Array(a)
  return x.length === b.length && x.every((v, i) => v === b[i])
}

/** Subscribe this browser (or take its subscription, if made for this server's key), and tell the server. */
async function register(key: string, scope: Scope) {
  await navigator.serviceWorker.register(WORKER, { scope: '/' })
  const reg = await navigator.serviceWorker.ready
  const k = bytes(key)
  let sub = await reg.pushManager.getSubscription()
  if (sub && !same(sub.options.applicationServerKey, k)) {
    await sub.unsubscribe()
    sub = null
  }
  sub ??= await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: k })
  const j = sub.toJSON()
  await api.savePush({
    endpoint: sub.endpoint,
    keys: { p256dh: j.keys?.p256dh ?? '', auth: j.keys?.auth ?? '' },
    scope,
    language: language(),
  })
}

/** Turn them on, or change what for. From a click: the browser may ask. False: not allowed. */
export async function turnOn(user: string, key: string, scope: Scope): Promise<boolean> {
  if ((await Notification.requestPermission()) !== 'granted') return false
  await register(key, scope)
  keep({ user, scope })
  return true
}

export async function turnOff() {
  keep(null)
  const reg = await navigator.serviceWorker.getRegistration('/')
  const sub = await reg?.pushManager.getSubscription()
  if (!sub) return
  const { endpoint } = sub
  // Either is enough to stop them: do both, whichever fails.
  const done = await Promise.allSettled([sub.unsubscribe(), api.dropPush(endpoint)])
  if (done.every((d) => d.status === 'rejected')) throw (done[1] as PromiseRejectedResult).reason
}

let renewed = 0
/**
 * Sideband was opened here: the server keeps notifying this device, in this session (signing
 * out ends it). Someone else's notifications end when another participant signs in.
 */
export async function renew(me: Me) {
  const k = kept()
  if (!k || support() !== 'yes' || !me.handle || Date.now() - renewed < DAY_MS) return
  try {
    if (k.user !== me.user_id) {
      await turnOff()
      return
    }
    if (Notification.permission !== 'granted') return
    const { key } = await api.push()
    if (!key) return
    await register(key, k.scope)
    renewed = Date.now()
  } catch {
    // The next time Sideband is opened.
  }
}

/** What is read needs no notification any more. */
export async function clearRead(marks: Record<string, number>) {
  if (!('serviceWorker' in navigator)) return
  try {
    const reg = await navigator.serviceWorker.getRegistration('/')
    for (const [channel, seq] of Object.entries(marks))
      for (const n of (await reg?.getNotifications({ tag: `channel:${channel}` })) ?? []) {
        const posts: { seq: number }[] = n.data?.posts ?? []
        if (posts.every((p) => p.seq <= seq)) n.close()
      }
  } catch {
    // They stay until touched.
  }
}

/** Calls `f` with the path of a post whose notification was touched while Sideband was open. */
export function onOpen(f: (path: string) => void): () => void {
  if (!('serviceWorker' in navigator)) return () => {}
  const g = (e: MessageEvent) => {
    const to = e.data?.open
    if (typeof to === 'string' && /^\/(p\/[\w%]+)?$/.test(to)) f(to)
  }
  navigator.serviceWorker.addEventListener('message', g)
  navigator.serviceWorker.startMessages()
  return () => navigator.serviceWorker.removeEventListener('message', g)
}
