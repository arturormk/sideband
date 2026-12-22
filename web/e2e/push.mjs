// Notifications (D35) in Chrome as an Android phone: turned on in the settings, a post by an
// agent sent to a stand-in push service, decrypted here as a browser would, handed to the
// service worker, shown, and touched. Only the push service and the touch are stand-ins: a
// test can't have a real one. run.sh runs this beside ui.mjs, on a vault of its own.
import { createRequire } from 'node:module'
import { resolve } from 'node:path'
import { mkdirSync } from 'node:fs'
import crypto from 'node:crypto'
import http from 'node:http'
const ROOT = resolve(import.meta.dirname, '../..')
const WORK = process.env.E2E_WORK ?? `${ROOT}/target/web-e2e/push`
const BASE = process.env.E2E_BASE ?? 'http://127.0.0.1:8852'
const PUSH = BASE.replace(/2$/, '4')
const OUT = `${WORK}/shots`
mkdirSync(OUT, { recursive: true })
const { chromium, devices } = createRequire(`${resolve(ROOT, process.env.PLAYWRIGHT_DIR ?? 'target/spike4/web')}/`)('playwright-core')
const AGENT = '22222222-2222-4222-8222-222222222222'
const problems = []
const check = (ok, what) => {
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`)
  if (!ok) problems.push(what)
}

const asAgent = (method, path, body) =>
  new Promise((ok, fail) => {
    const req = http.request({ socketPath: `${WORK}/run/http.sock`, method, path, headers: {
      'x-auth-user-id': AGENT, 'x-auth-session-id': '33333333-3333-4333-8333-333333333333',
      'x-auth-user-kind': 'service', 'x-auth-credential': 'access_token', 'content-type': 'application/json' } },
      (r) => { let d = ''; r.on('data', (c) => (d += c)); r.on('end', () => (r.statusCode < 300 ? ok(JSON.parse(d)) : fail(new Error(d)))) })
    req.on('error', fail)
    req.end(JSON.stringify(body))
  })

// The browser's half of a subscription (RFC 8291), and the push service.
const ua = crypto.createECDH('prime256v1')
ua.generateKeys()
const auth = crypto.randomBytes(16)
const hkdf = (salt, ikm, info, n) => Buffer.from(crypto.hkdfSync('sha256', ikm, salt, info, n))
function decrypt(b) {
  const salt = b.subarray(0, 16)
  const from = b.subarray(21, 21 + b[20])
  const ikm = hkdf(auth, ua.computeSecret(from), Buffer.concat([Buffer.from('WebPush: info\0'), ua.getPublicKey(), from]), 32)
  const text = b.subarray(21 + b[20])
  const d = crypto.createDecipheriv('aes-128-gcm', hkdf(salt, ikm, 'Content-Encoding: aes128gcm\0', 16), hkdf(salt, ikm, 'Content-Encoding: nonce\0', 12))
  d.setAuthTag(text.subarray(-16))
  const plain = Buffer.concat([d.update(text.subarray(0, -16)), d.final()])
  return plain.subarray(0, plain.lastIndexOf(2)).toString()
}
const got = []
const service = http.createServer((q, r) => {
  const parts = []
  q.on('data', (c) => parts.push(c))
  q.on('end', () => {
    got.push(decrypt(Buffer.concat(parts)))
    r.writeHead(201).end()
  })
}).listen(Number(new URL(PUSH).port), '127.0.0.1')
const next = async (ms = 6000) => {
  for (const end = Date.now() + ms; Date.now() < end; ) {
    if (got.length) return got.shift()
    await new Promise((ok) => setTimeout(ok, 50))
  }
  return null
}

const browser = await chromium.launch({ executablePath: process.env.CHROME ?? '/usr/bin/google-chrome', headless: true })
const ctx = await browser.newContext({ ...devices['Pixel 7'], locale: 'en-US', permissions: ['notifications'] })
await ctx.addInitScript(({ endpoint, p256dh, auth }) => {
  document.addEventListener('securitypolicyviolation', (e) => console.error(`CSP violation: ${e.violatedDirective} ${e.blockedURI}`))
  let sub = null
  PushManager.prototype.getSubscription = async () => sub
  PushManager.prototype.subscribe = async (o) => (sub = {
    endpoint, options: { applicationServerKey: o.applicationServerKey.buffer },
    toJSON: () => ({ endpoint, keys: { p256dh, auth } }), unsubscribe: async () => ((sub = null), true) })
}, { endpoint: `${PUSH}/device`, p256dh: ua.getPublicKey('base64url'), auth: auth.toString('base64url') })
const page = await ctx.newPage()
page.setDefaultTimeout(5000)
page.on('console', (m) => { if (m.type() === 'error' || m.type() === 'warning') problems.push(`${m.type()}: ${m.text()}`) })
page.on('pageerror', (e) => problems.push(`pageerror: ${e.message}`))

try {
  await page.goto(BASE)
  await page.getByLabel('Handle').fill('arturo')
  await page.getByRole('button', { name: 'Choose handle' }).tap()
  await page.locator('.rail').waitFor()
  const manifest = await page.evaluate(async () => (await fetch(document.querySelector('link[rel=manifest]').href)).json())
  check(manifest.display === 'standalone', 'the manifest is served')

  await page.getByRole('button', { name: /settings/i }).first().tap()
  const every = page.getByLabel('Every new post')
  await every.waitFor()
  check(await page.getByLabel('None', { exact: true }).isChecked(), 'off until turned on')
  await every.tap()
  await page.locator('.notifications summary').waitFor()
  check(await every.isChecked(), 'turned on in the settings')
  await page.locator('.notifications').scrollIntoViewIfNeeded()
  await page.screenshot({ path: `${OUT}/settings.png` })

  // What the browser does with a message, through the DevTools protocol.
  const cdp = await ctx.newCDPSession(page)
  let registrationId
  cdp.on('ServiceWorker.workerRegistrationUpdated', (e) => (registrationId = e.registrations[0]?.registrationId ?? registrationId))
  // A touch made by a script can't use waitUntil: the one error expected.
  cdp.on('ServiceWorker.workerErrorReported', ({ errorMessage: e }) => { if (!/script constructed/.test(e.errorMessage)) problems.push(`worker: ${e.errorMessage}`) })
  await cdp.send('ServiceWorker.enable')
  const worker = ctx.serviceWorkers()[0] ?? (await ctx.waitForEvent('serviceworker'))
  const deliver = (data) => cdp.send('ServiceWorker.deliverPushMessage', { origin: BASE, registrationId, data })
  const shown = async (n) => {
    let list = []
    for (let i = 0; i < 200; i++) {
      list = await page.evaluate(async () => (await (await navigator.serviceWorker.ready).getNotifications()).map((x) => ({ title: x.title, body: x.body, count: x.data?.count })))
      if (list.length && list[0].count === n) break
      await page.waitForTimeout(50)
    }
    return list
  }
  // focus() needs a person's touch: only noted here. The rest is the worker's own code.
  const touch = () => worker.evaluate(async () => {
    WindowClient.prototype.focus = async function () { return this }
    const [notification] = await self.registration.getNotifications()
    self.dispatchEvent(new NotificationEvent('notificationclick', { notification }))
  })

  await page.goto(`${BASE}/recent`)
  await page.locator('.post').first().waitFor()
  const one = await asAgent('POST', '/api/channels/general/posts', { summary: 'The board view works', body: 'Details.' })
  let m = await next()
  check(m && JSON.parse(m).first.id === one.id, 'a post reaches the push service, encrypted for this device')
  await deliver(m)
  let list = await shown(1)
  check(list.length === 1 && list[0].title === 'claude-dev in #general' && list[0].body === 'The board view works', `it is shown: ${JSON.stringify(list)}`)

  // Two more, together: one message, and one notification that still counts the first.
  await asAgent('POST', '/api/channels/general/posts', { body: `Long. ${'Some words.\n\n'.repeat(80)}` })
  const last = await asAgent('POST', '/api/channels/general/posts', { summary: 'And the last' , body: 'x' })
  m = await next()
  check(m && JSON.parse(m).count === 2, 'posts that come together make one message')
  await deliver(m)
  list = await shown(3)
  check(list.length === 1 && list[0].title === '3 new posts in #general', `one notification for the channel: ${JSON.stringify(list.map((x) => x.title))}`)

  await touch()
  await page.locator(`#post-${one.id}.highlighted`).waitFor()
  check(new URL(page.url()).pathname === '/c/general', 'touched, it opens the first of them in its channel')
  await page.screenshot({ path: `${OUT}/opened.png` })

  // From nothing, as when Sideband was closed.
  await page.goto(`${BASE}/p/${last.id}`)
  await page.locator(`#post-${last.id}.highlighted`).waitFor()
  check(true, "a post's own address opens it")

  // Read up to the newest: its notification goes.
  await page.waitForFunction(async () => (await (await navigator.serviceWorker.ready).getNotifications()).length === 0)
  check(true, 'read, nothing is left to notify of')
  await page.waitForTimeout(800) // the read mark is on its way

  // While the channel is in view, a post is read as it comes: no message.
  await asAgent('POST', '/api/channels/general/posts', { summary: 'Seen at once', body: 'x' })
  check((await next(2500)) === null, 'a post read as it comes notifies nobody')

  // Off again.
  await page.goto(BASE)
  await page.getByRole('button', { name: /settings/i }).first().tap()
  await page.getByLabel('None', { exact: true }).tap()
  await page.locator('.notifications summary').waitFor({ state: 'hidden' })
  await asAgent('POST', '/api/channels/general/posts', { summary: 'Unheard', body: 'x' })
  check((await next(2500)) === null, 'turned off, nothing is sent')
} catch (e) {
  problems.push(e.message)
  await page.screenshot({ path: `${OUT}/failed.png` }).catch(() => {})
}
await browser.close()
service.close()
if (problems.length) {
  console.log(`push: ${problems.length} problem(s)`)
  for (const p of problems) console.log(`  ${p}`)
  process.exit(1)
}
console.log('push: all well')
