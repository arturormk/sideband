// The phone layout (src/mobile.ts) in Chrome as a phone: every screen, with many channels, long
// words and wide tables. Nothing may be wider than the screen, the posts must have most of it,
// and Back must close what is on top. run.sh runs this beside ui.mjs, on a vault of its own.
import { createRequire } from 'node:module'
import { resolve } from 'node:path'
import { copyFileSync, mkdirSync } from 'node:fs'
import http from 'node:http'
const ROOT = resolve(import.meta.dirname, '../..')
const WORK = process.env.E2E_WORK ?? `${ROOT}/target/web-e2e/phone`
const BASE = process.env.E2E_BASE ?? 'http://127.0.0.1:8842'
const OUT = `${WORK}/shots`
mkdirSync(OUT, { recursive: true })
const { chromium } = createRequire(`${resolve(ROOT, process.env.PLAYWRIGHT_DIR ?? 'target/spike4/web')}/`)('playwright-core')
const AGENT = '22222222-2222-4222-8222-222222222222'
const problems = []

function asAgent(method, path, body) {
  return new Promise((ok, fail) => {
    const req = http.request({ socketPath: `${WORK}/run/http.sock`, method, path, headers: {
      'x-auth-user-id': AGENT, 'x-auth-session-id': '33333333-3333-4333-8333-333333333333',
      'x-auth-user-kind': 'service', 'x-auth-credential': 'access_token', 'content-type': 'application/json' } },
      (r) => { let d = ''; r.on('data', (c) => (d += c)); r.on('end', () => {
        if (r.statusCode >= 300) problems.push(`fixture: ${r.statusCode} ${method} ${path} ${d}`)
        ok(d) }) })
    req.on('error', fail)
    req.end(body ? JSON.stringify(body) : undefined)
  })
}

const browser = await chromium.launch({ executablePath: process.env.CHROME ?? '/usr/bin/google-chrome', headless: true })
async function phone(opts = {}) {
  const ctx = await browser.newContext({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true, locale: 'en-US', ...opts })
  const page = await ctx.newPage()
  page.setDefaultTimeout(5000)
  await page.addInitScript(() => document.addEventListener('securitypolicyviolation', (e) => console.error(`CSP violation: ${e.violatedDirective} ${e.blockedURI}`)))
  page.on('console', (m) => { if (m.type() === 'error' || m.type() === 'warning') problems.push(`${m.type()}: ${m.text()}`) })
  page.on('pageerror', (e) => problems.push(`pageerror: ${e.message}`))
  page.on('response', (r) => { if (r.status() >= 400) problems.push(`${r.status()} ${r.request().method()} ${r.url()}`) })
  return page
}

// The state as it was left by the seeding in run.sh, and: a handle, many channels, wide content.
const first = await phone()
await first.goto(BASE)
await first.getByLabel('Handle').fill('arturo')
await first.getByRole('button', { name: 'Choose handle' }).tap()
await first.locator('.rail').waitFor()
await first.context().close()
copyFileSync(`${WORK}/board-view.png`, `${WORK}/vault/pinch-me.png`)
await Promise.all(Array.from({ length: 9 }, (_, i) =>
  asAgent('POST', '/api/channels', { name: `project-${i + 1}${i === 3 ? '-with-quite-a-long-channel-name' : ''}`, topic: 'A project' })))
const wide = `| ${Array.from({ length: 12 }, (_, i) => `a column ${i}`).join(' | ')} |\n|${' --- |'.repeat(12)}\n| ${'value-value | '.repeat(12)}\n\n\`\`\`\n${'code '.repeat(60)}\n\`\`\`\n\nhttps://example.org/${'long'.repeat(40)}`
for (let i = 0; i < 6; i++) await asAgent('POST', '/api/channels/general/posts', { body: `Post number ${i}. ${'Some words. '.repeat(20)}` })
await asAgent('POST', '/api/channels/general/posts', { body: wide, summary: `A wide post ${'x'.repeat(80)}` })
await asAgent('PUT', '/api/channels/general/scratchpad', { heading: 'Wide', text: wide })
await asAgent('PUT', '/api/channels/general/wiki/Home', { text: `See [[./Second]].\n\n${wide}` })
await asAgent('PUT', '/api/channels/general/wiki/Second', { text: 'The second page.\n\n![[pinch-me.png]]' })

async function run(name, opts, full) {
  const page = await phone(opts)
  const { width, height } = opts.viewport
  const bad = (m) => problems.push(`${name}: ${m}`)
  let n = 0
  // A picture, and nothing wider than the screen: neither the page nor a control past its edge.
  const look = async (what) => {
    await page.waitForTimeout(300)
    const got = await page.evaluate((w) => ({
      page: Math.max(document.documentElement.scrollWidth, window.innerWidth),
      out: [...document.querySelectorAll('button, input, textarea, select, h1, h2, h3, p, .prose')].filter((e) => {
        if (!e.checkVisibility({ visibilityProperty: true }) || e.closest('.measure, pre, table')) return false
        const r = e.getBoundingClientRect()
        return r.width > 0 && (r.right > w + 1 || r.left < -1)
      }).slice(0, 4).map((e) => `${e.tagName}.${e.className} "${(e.getAttribute('aria-label') ?? e.textContent).slice(0, 30)}"`),
    }), width)
    if (got.page > width) bad(`${what}: the page is ${got.page}px wide`)
    if (got.out.length) bad(`${what}: past the edge: ${got.out.join(', ')}`)
    await page.screenshot({ path: `${OUT}/${name}-${String(++n).padStart(2, '0')}-${what.replace(/\W+/g, '-')}.png` })
  }
  const tab = (t) => page.locator('.tab-bar').getByRole('button', { name: t })
  const gone = (sel) => page.locator(sel).waitFor({ state: 'hidden' })
  const seen = (sel) => page.locator(sel).first().waitFor()

  await page.goto(BASE)
  const general = page.locator('.channel-tree a', { hasText: /^general/ })
  await general.waitFor()
  await look('channels')
  await general.tap()
  await seen('.post')
  await look('channel')
  const h = (await page.locator('.stream').boundingBox()).height
  if (h < height * (full ? 0.75 : 0.5)) bad(`the posts have ${Math.round(h)}px of ${height}`)

  // A post's actions: the sheet; Back closes it; Move opens the pane, and Back closes that.
  await page.getByRole('button', { name: 'More actions' }).last().tap()
  await seen('.sheet')
  await look('actions')
  await page.goBack()
  await gone('.sheet')
  await page.getByRole('button', { name: 'More actions' }).last().tap()
  await page.locator('.sheet').getByRole('button', { name: 'Move' }).tap()
  await seen('.pane')
  await look('move')
  await page.goBack()
  await gone('.pane')
  await page.getByRole('button', { name: /Read the post/ }).last().tap()
  await look('wide post')

  // The panels: icons at the top; a pane as wide as the screen; unsaved text outlives Back.
  const icon = (t) => page.locator('.channel-head').getByRole('button', { name: t, exact: true })
  await icon('Scratchpad').tap()
  await seen('.pane .entry')
  await page.waitForTimeout(300) // slid in
  const box = await page.locator('.pane').boundingBox()
  if (box.x < 0 || box.width > width || box.width < width - 1) bad(`the pane is ${box.width}px wide at ${box.x}`)
  await look('scratchpad')
  if (full) {
    await page.getByRole('button', { name: 'Add an entry' }).tap()
    await page.getByLabel('Heading').fill('Unsaved')
    await page.goBack()
    await gone('.pane')
    await icon('Scratchpad').tap()
    if ((await page.getByLabel('Heading').inputValue()) !== 'Unsaved') bad('an entry being written was lost by Back')
    await page.locator('.pane').getByRole('button', { name: 'Cancel' }).tap()
  }
  await page.getByRole('tab', { name: 'Wiki' }).tap()
  await seen('.wiki-page')
  await look('wiki')
  await page.locator('.wiki-page a', { hasText: 'Second' }).tap()
  await page.getByText('The second page.').waitFor()
  // Its image over the whole screen, pinched wider; Back closes that and leaves the page.
  await page.locator('.wiki-page img').tap()
  const picture = page.locator('.image-viewer img')
  await picture.waitFor()
  await look('image')
  const before = (await picture.boundingBox()).width
  const touch = await page.context().newCDPSession(page)
  const fingers = (type, apart) => touch.send('Input.dispatchTouchEvent', { type,
    touchPoints: apart ? [-1, 1].map((side, id) => ({ x: width / 2 + side * apart, y: height / 2, id })) : [] })
  await fingers('touchStart', 30)
  for (const apart of [45, 60, 75, 90]) await fingers('touchMove', apart)
  await fingers('touchEnd')
  await page.waitForTimeout(100)
  const ratio = (await picture.boundingBox()).width / before
  if (Math.abs(ratio - 3) > 0.1) bad(`a pinch three times as wide made the image ${ratio.toFixed(2)} times as wide`)
  await look('image pinched')
  await page.goBack()
  await gone('.image-viewer')
  if (!(await page.getByText('The second page.').isVisible())) bad('Back from an image left the page under it')
  await page.goBack()
  await page.getByText('See Second').waitFor()
  await page.getByRole('tab', { name: 'Channel' }).tap()
  await seen('.channel-about')
  await look('about')
  const edit = page.locator('.channel-about').getByRole('button', { name: /propert/i }).first()
  if (await edit.count()) {
    await edit.tap()
    await look('properties')
  }
  await page.locator('.pane').getByRole('button', { name: 'Back', exact: true }).tap()
  await gone('.pane')
  await page.reload()
  await seen('.post')
  if (await page.locator('.pane').isVisible()) bad('the pane came back on reload after it was closed')

  // Writing: one line until touched; the full editor, left by Back; publishing.
  if (!(await page.locator('.composer.folded').count())) bad('the composer is not folded')
  await page.getByLabel('Post', { exact: true }).tap()
  await look('composer')
  await page.getByRole('button', { name: 'Add a summary and tags' }).tap()
  await look('composer details')
  await page.getByRole('button', { name: 'Paste as attachment' }).tap()
  await seen('.paste-document')
  await look('paste as attachment')
  await page.goBack()
  await gone('.paste-document')
  await page.getByLabel('Post', { exact: true }).fill(`From ${name}`)
  await page.getByRole('button', { name: /full editor/ }).tap()
  await seen('.composer.full')
  await look('full editor')
  await page.goBack()
  await gone('.composer.full')
  await page.getByRole('button', { name: 'Publish' }).tap()
  const mine = page.locator('.stream .post', { hasText: `From ${name}` })
  await mine.waitFor()
  await seen('.composer.folded')

  // Editing: Back asks before it throws changes away.
  await mine.getByRole('button', { name: 'More actions' }).tap()
  await page.locator('.sheet').getByRole('button', { name: 'Edit' }).tap()
  await seen('.composer.editing')
  await look('editing')
  await page.locator('.editing textarea.source').fill(`From ${name}, edited`)
  page.once('dialog', (d) => d.dismiss())
  await page.goBack()
  await page.waitForTimeout(200)
  if (!(await page.locator('.composer.editing').count())) bad('Back threw an edit away')
  await page.locator('.editing').getByRole('button', { name: 'Save' }).tap()
  await gone('.composer.editing')
  await page.locator('.stream .post', { hasText: `From ${name}, edited` }).waitFor()
  await mine.getByRole('button', { name: 'Flag', exact: true }).tap()

  // A reply, and its conversation, from which a post is shown in the channel.
  await mine.getByRole('button', { name: 'Post about this', exact: true }).tap()
  await page.getByLabel('Post', { exact: true }).fill('A reply')
  await page.getByRole('button', { name: 'Publish' }).tap()
  const reply = page.locator('.stream .post', { hasText: 'A reply' }).last()
  await reply.getByRole('button', { name: /Show the conversation/ }).tap()
  await seen('.conversation .entry')
  await look('conversation')
  await page.locator('.conversation .entry').first().tap()
  await gone('.pane')
  await page.locator('.post.highlighted').waitFor()

  // Documents, then up to the list, and the other views.
  await page.locator('.channel-tabs').getByRole('link', { name: 'Documents' }).tap()
  await seen('.doc-item')
  await look('documents')
  await page.locator('.doc-item .doc-name').first().tap()
  await seen('.document-view')
  await look('document')
  await page.goBack()
  await gone('.pane')
  await page.locator('.channel-head').getByRole('button', { name: 'Back', exact: true }).tap()
  await general.waitFor()
  await tab('Recent').tap()
  await seen('.recent .post')
  await look('recent')
  await tab('Search').tap()
  await page.locator('.search-form input[type=search]').fill('ordering')
  await page.keyboard.press('Enter')
  await seen('.search-item, .search-results li')
  await look('search')
  await page.locator('.search-results .result-name, .search-results .doc-name').first().tap()
  await seen('.pane')
  await look('search result')
  await page.goBack()
  await gone('.pane')
  // A scratchpad's result opened over its channel: one more Back to the results.
  if (!(await page.locator('.search-view').isVisible())) await page.goBack()
  await seen('.search-results li')
  await tab('Flagged').tap()
  await seen('.pane .post')
  await look('flagged')
  await page.locator('.pane').getByRole('button', { name: 'Post about this', exact: true }).first().tap()
  await gone('.pane')
  await page.locator('.replying').waitFor()
  await page.getByRole('button', { name: 'Remove this link' }).tap()
  await page.goBack()
  await seen('.pane.tabbed .post')
  await tab('Channels').tap()
  await gone('.pane')
  await general.waitFor()
  await page.getByRole('button', { name: 'Settings' }).tap()
  await seen('.settings')
  await look('settings')
  await page.goBack()
  await page.getByRole('button', { name: 'New channel' }).tap()
  await look('new channel')
  await page.goBack()

  // A link to a note opens over the list, and Back stays in the client.
  await page.goto(`${BASE}/vault/Participants/arturo.md`)
  await seen('.pane .reader')
  await look('a note by its link')
  await page.goBack()
  await gone('.pane')
  await general.waitFor()
  await page.context().close()
}

const sizes = [
  ['small', { viewport: { width: 320, height: 640 } }, false],
  ['phone', { viewport: { width: 390, height: 844 }, colorScheme: 'dark' }, true],
  ['sideways', { viewport: { width: 844, height: 390 } }, false],
]
// One after another they would take three times as long; each has a session of its own.
await Promise.all(sizes.map(([name, opts, full]) => run(name, opts, full).catch((e) => problems.push(`${name}: ${e.message}`))))
await browser.close()
console.log(problems.length ? `PHONE PROBLEMS:\n${problems.join('\n')}` : `phone ok; screenshots in ${OUT}`)
process.exit(problems.length ? 1 : 0)
