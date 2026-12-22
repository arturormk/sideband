// The service worker (D35): shows a notification for new posts and opens the post it is about.
// Nothing else: no cache, no fetch handler, so the client is always the server's. The messages
// are made by server/src/push.rs; what posts say is shown as plain text.
const TEXT = {
  en: { many: (n, c) => `${n} new posts in #${c}`, one: (a, c) => `${a} in #${c}`, none: 'New posts' },
  es: { many: (n, c) => `${n} publicaciones nuevas en #${c}`, one: (a, c) => `${a} en #${c}`, none: 'Publicaciones nuevas' },
}
const LINES = 4

self.addEventListener('install', () => self.skipWaiting())
self.addEventListener('activate', (e) => e.waitUntil(self.clients.claim()))

self.addEventListener('push', (e) => {
  let m = null
  try {
    m = e.data.json()
  } catch {
    // Every push must show something, or the browser takes the permission away.
  }
  e.waitUntil(m && m.channel ? inTurn(() => show(m)) : self.registration.showNotification('Sideband', { body: TEXT.en.none, icon: '/assets/icon-192.png' }))
})

// One after another: each builds on the notification the one before it left.
let last = Promise.resolve()
function inTurn(f) {
  const done = last.then(f)
  last = done.catch(() => {})
  return done
}

/** One notification per channel: what an earlier one still says, unless read since, stays in it. */
async function show(m) {
  const tag = `channel:${m.channel}`
  let { count, first, posts } = m
  const old = (await self.registration.getNotifications({ tag }).catch(() => []))[0]?.data
  if (old && old.first && old.first.seq > m.read && old.first.seq < first.seq) {
    count += old.count
    first = old.first
    posts = [...old.posts, ...posts].slice(-LINES)
  }
  const text = TEXT[m.language] ?? TEXT.en
  const one = count === 1
  await self.registration.showNotification(one ? text.one(posts[0].author, m.name) : text.many(count, m.name), {
    body: one ? posts[0].text : posts.map((p) => `${p.author}: ${p.text}`).join('\n'),
    lang: m.language,
    tag,
    renotify: true,
    icon: '/assets/icon-192.png',
    badge: '/assets/icon-badge.png',
    data: { count, first, posts },
  })
}

self.addEventListener('notificationclick', (e) => {
  e.notification.close()
  const id = e.notification.data?.first?.id
  e.waitUntil(open(id ? `/p/${encodeURIComponent(id)}` : '/'))
})

/** In a Sideband already open, without loading it again (a post being written stays), else a new one. */
async function open(url) {
  const all = await self.clients.matchAll({ type: 'window', includeUncontrolled: true })
  const c = all.find((w) => w.focused) ?? all.find((w) => w.visibilityState === 'visible') ?? all[0]
  if (c) {
    try {
      const w = await c.focus()
      w.postMessage({ open: url })
      return
    } catch {
      // It can't be brought forward: a new window.
    }
  }
  await self.clients.openWindow(url)
}
