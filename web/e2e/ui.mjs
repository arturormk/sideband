// The web client end to end in Chrome, against the scratch Sideband that run.sh starts.
// Fails on any console error, CSP violation or failed request it didn't cause on purpose.
import { createRequire } from 'node:module'
import { resolve } from 'node:path'
const ROOT = resolve(import.meta.dirname, '../..')
const WORK = `${ROOT}/target/web-e2e`
const { chromium } = createRequire(`${resolve(ROOT, process.env.PLAYWRIGHT_DIR ?? 'target/spike4/web')}/`)('playwright-core')
import http from 'node:http'
import { readFileSync } from 'node:fs'

const BASE = 'http://127.0.0.1:8832'
const SOCK = `${WORK}/run/http.sock`
const OUT = `${WORK}/shots`
const problems = []

function asAgent(user, method, path, body) {
  return new Promise((ok, fail) => {
    const req = http.request({ socketPath: SOCK, method, path, headers: {
      'x-auth-user-id': user, 'x-auth-session-id': '33333333-3333-4333-8333-333333333333',
      'x-auth-user-kind': 'service', 'x-auth-credential': 'access_token', 'content-type': 'application/json' } },
      (r) => { let d = ''; r.on('data', (c) => (d += c)); r.on('end', () => ok(d)) })
    req.on('error', fail)
    req.end(body ? JSON.stringify(body) : undefined)
  })
}

const browser = await chromium.launch({ executablePath: process.env.CHROME ?? '/usr/bin/google-chrome', headless: true })
async function newPage(opts = {}) {
  const ctx = await browser.newContext({ viewport: { width: 1440, height: 900 }, locale: 'en-US', ...opts })
  const page = await ctx.newPage()
  await page.addInitScript(() => {
    document.addEventListener('securitypolicyviolation', (e) =>
      console.error(`CSP violation: ${e.violatedDirective} ${e.blockedURI}`))
  })
  page.on('console', (m) => { if (m.type() === 'error' || m.type() === 'warning') problems.push(`${m.type()}: ${m.text()}`) })
  page.on('pageerror', (e) => problems.push(`pageerror: ${e.message}`))
  page.on('response', (r) => { if (r.status() >= 400) problems.push(`${r.status()} ${r.request().method()} ${r.url()}`) })
  return page
}

const page = await newPage()
const step = async (name) => { await page.waitForTimeout(250); await page.screenshot({ path: `${OUT}/${name}.png` }) }

await page.goto(`${BASE}/c/general`)
await page.getByLabel('Handle').waitFor()
await step('01-handle')
await page.getByLabel('Handle').fill('arturo')
await page.getByRole('button', { name: 'Choose handle' }).click()
await page.getByText('VaultDB\u2019s ORDER BY now compares').or(page.getByText("VaultDB's ORDER BY now compares")).first().waitFor()
await step('02-stream')

await page.getByRole('button', { name: /Read the post/ }).click()
await step('03-expanded')
await page.locator('.post .prose a', { hasText: 'TEST_RESULTS' }).click()
await page.locator('.reader table').waitFor()
await step('04-document')

// The rail's and the pane's inner edges resize them; a double click resets; kept on reload.
const widthOf = (sel) => page.locator(sel).evaluate((e) => Math.round(e.getBoundingClientRect().width))
const drag = async (sel, dx) => {
  const b = await page.locator(sel).boundingBox()
  const x = b.x + b.width / 2, y = b.y + b.height / 2
  await page.mouse.move(x, y)
  await page.mouse.down()
  await page.mouse.move(x + dx / 2, y)
  await page.mouse.move(x + dx, y)
  await page.mouse.up()
}
const pane0 = await widthOf('.pane'), rail0 = await widthOf('.rail')
await drag('.pane-resize', -200)
await drag('.rail-resize', 64)
if ((await widthOf('.pane')) !== pane0 + 200) problems.push(`pane: ${pane0} dragged 200 wider is ${await widthOf('.pane')}`)
if ((await widthOf('.rail')) !== rail0 + 64) problems.push(`rail: ${rail0} dragged 64 wider is ${await widthOf('.rail')}`)
await page.locator('.pane-resize').focus()
await page.keyboard.press('ArrowRight')
if ((await widthOf('.pane')) !== pane0 + 184) problems.push(`pane: ArrowRight should narrow it by 16`)
await page.reload()
await page.locator('.pane').waitFor()
if ((await widthOf('.pane')) !== pane0 + 184) problems.push(`pane: width not kept on reload`)
await step('04b-resized')
await page.locator('.pane-resize').dblclick()
await page.locator('.rail-resize').dblclick()
if ((await widthOf('.pane')) !== pane0 || (await widthOf('.rail')) !== rail0) problems.push('a double click should reset the widths')

await page.getByRole('tab', { name: 'Scratchpad', exact: true }).click()
await page.getByRole('button', { name: 'Add an entry' }).click()
await page.getByLabel('Heading').fill('Current focus')
await page.getByLabel('Text').fill('Trying the **web client** before the first trial.')
await page.getByRole('button', { name: 'Add entry' }).click()
await page.locator('.pad.mine .entry h4', { hasText: 'Current focus' }).waitFor()
await step('05-scratchpad')

// Removing an entry (D21): kept among removed entries, or deleted for good.
async function addEntry(heading, text) {
  await page.getByRole('button', { name: 'Add an entry' }).click()
  await page.getByLabel('Heading').fill(heading)
  await page.getByLabel('Text').fill(text)
  await page.getByRole('button', { name: 'Add entry' }).click()
  await page.locator('.pad.mine > .entry h4', { hasText: heading }).waitFor()
}
await addEntry('Idea', 'A stale idea.')
await addEntry('Wifi', 'The password is hunter2.')
const ownEntry = (h) => page.locator('.pad.mine > .entry', { has: page.locator('h4', { hasText: h }) })
await ownEntry('Idea').getByRole('button', { name: 'Remove' }).click()
await step('05b-remove-entry')
await ownEntry('Idea').getByRole('button', { name: 'Keep it among removed entries' }).click()
const removedList = page.locator('.pad.mine .removed-entries')
await removedList.locator('summary', { hasText: '1 removed entry' }).click()
await removedList.locator('.entry', { hasText: 'A stale idea.' }).waitFor()
await ownEntry('Wifi').getByRole('button', { name: 'Remove' }).click()
await ownEntry('Wifi').getByRole('button', { name: 'Delete for good' }).click()
await ownEntry('Wifi').waitFor({ state: 'detached' })
if (await page.getByText('hunter2').count()) problems.push('an entry deleted for good is still shown')
await step('05c-removed-entries')
await removedList.getByRole('button', { name: 'Delete for good' }).click()
await removedList.getByRole('button', { name: 'Delete for good' }).click()
await removedList.waitFor({ state: 'detached' })
// Every channel's scratchpads at once: read only, removed entries left out; a channel's name
// opens it, with its own scratchpad again.
await page.getByRole('button', { name: 'All channels' }).click()
const allPads = page.locator('.pad', { has: page.locator('.pad-channel', { hasText: 'general' }) })
await allPads.locator('.entry h4', { hasText: 'Current focus' }).first().waitFor()
if ((await allPads.locator('.pad-author').count()) !== 3) problems.push('all scratchpads: expected three authors in general')
if (await page.locator('.pad .removed-entries, .pad .add-entry').count()) problems.push('all scratchpads: removed entries or editing shown')
await step('05d-all-scratchpads')
await allPads.locator('.pad-channel a').click()
await page.locator('.pad.mine').waitFor()

// Compose: text with a mention, a summary, an image through tus, a Markdown document.
await page.getByLabel('Post', { exact: true }).fill('Here is the board after the change, @claude-dev. Looks right to me.')
await page.getByRole('button', { name: 'Add a summary and tags' }).click()
await page.getByRole('textbox', { name: /^Summary/ }).fill('The board view sorts priorities correctly now.')
await page.getByRole('textbox', { name: /^Tags/ }).fill('wherzdat review')
await page.locator('input[type=file]').setInputFiles(['board-view.png', 'notes.md'].map((f) => `${WORK}/${f}`))
await page.locator('.pending .file', { hasText: 'board-view.png' }).waitFor()
await page.waitForFunction(() => !document.querySelector('.pending progress'))
await step('06-composer')
await page.getByRole('button', { name: 'Publish' }).click()
await page.locator('.post .seq', { hasText: /^3$/ }).waitFor()
await page.locator('.post').last().locator('.thumb img').waitFor()
await step('07-published')

// Live: an agent replies mentioning arturo; it must appear without a reload.
const posts = JSON.parse(await asAgent('22222222-2222-4222-8222-222222222222', 'GET', '/api/channels/general/posts'))
const mine = posts.posts.find((p) => p.seq === 3)
const imagePath = JSON.stringify(mine.attachments).match(/[^"]*board-view[^"]*\.png/)[0].replace(/^\/files\//, '')
await asAgent('22222222-2222-4222-8222-222222222222', 'POST', '/api/channels/general/posts', {
  body: 'Confirmed on my side, @arturo. Dates stay text for now.', reply_to: mine.id, mentions: ['arturo'] })
await page.locator('.post.mentions-me').waitFor({ timeout: 5000 })
await step('08-live-mention')

await page.locator('.post').last().locator('.reply-to').click()
await page.waitForTimeout(400)

// The image opens in the pane.
await page.locator('.post .thumb').first().click()
await page.locator('.full-image').waitFor()
await step('09-image')
// From there, over the whole window: zoomed by the wheel at the pointer, dragged, fitted, closed.
const viewer = page.locator('.image-viewer')
const inViewer = () => viewer.locator('img').boundingBox()
const near = (a, b) => Math.abs(a - b) < 1.5
await page.locator('.full-image').click()
await viewer.waitFor()
const fitted = await inViewer()
if (!near(fitted.x + fitted.width / 2, 720) || !near(fitted.y + fitted.height / 2, 450)) problems.push('the viewer does not centre the image')
await page.mouse.move(600, 400)
await page.mouse.wheel(0, -600)
await page.waitForTimeout(100)
const zoomed = await inViewer()
if (zoomed.width < fitted.width * 2) problems.push('the wheel does not zoom the image')
if (!near(600 - zoomed.x, (600 - fitted.x) * zoomed.width / fitted.width)) problems.push('the wheel does not zoom at the pointer')
await page.mouse.down()
await page.mouse.move(650, 430, { steps: 4 })
await page.mouse.up()
const dragged = await inViewer()
if (!near(dragged.x - zoomed.x, 50) || !near(dragged.y - zoomed.y, 30)) problems.push(`dragged the image by ${dragged.x - zoomed.x}, ${dragged.y - zoomed.y}, not 50, 30`)
await step('09a-image-viewer')
await viewer.getByRole('button', { name: 'Fit in the window' }).click()
if (!near((await inViewer()).width, fitted.width)) problems.push('the image is not fitted again')
await page.mouse.dblclick(720, 450)
if (!near((await inViewer()).width, fitted.width * 2)) problems.push('a double click does not zoom the image')
await page.keyboard.press('0')
await page.mouse.click(40, 860) // beside the image
await viewer.waitFor({ state: 'detached' })
await page.locator('.image-button').press('Enter')
await viewer.waitFor()
await page.keyboard.press('Escape')
await viewer.waitFor({ state: 'detached' })

// The image stays in its own tab while the scratchpad is shown; narrowed, the tabs are icons.
await page.getByRole('tab', { name: 'Scratchpad', exact: true }).click()
if (await page.getByRole('tab', { name: 'Attachment', exact: true }).count() !== 1) problems.push('the attachment should keep its tab')
await page.locator('.pane-resize').focus()
await page.keyboard.press('End')
await page.locator('.pane-resize').press('Home')
await page.locator('.pane-head.compact').waitFor()
if (await page.locator('[role=tablist] .tab-label').count() !== 0) problems.push('a narrow pane should show its tabs as icons')
await step('09b-tabs-narrow')
// Widened, the words come back (four tabs need more than the default width); a double click resets.
await page.locator('.pane-resize').press('End')
await page.locator('.pane-head:not(.compact):not(.measure)').waitFor()
await page.locator('.pane-resize').dblclick()
// Closed, the pane leaves its tabs as icons at the right edge, to open it again.
await page.getByRole('button', { name: 'Close the side pane' }).click()
await page.locator('.pane-strip').getByRole('button', { name: 'Scratchpad', exact: true }).click()
await page.getByRole('tab', { name: 'Scratchpad', selected: true }).waitFor()

// A scratchpad entry changed elsewhere while being edited: shown, not overwritten.
await page.locator('.pad.mine .entry').first().getByRole('button', { name: 'Edit' }).click()
await page.locator('.pad.mine textarea').fill('My edit.')
await fetch(`${BASE}/api/channels/general/scratchpad`, { method: 'PUT', headers: { 'content-type': 'application/json' },
  body: JSON.stringify({ heading: 'Current focus', text: 'Changed in Obsidian meanwhile.' }) })
await page.getByRole('button', { name: 'Save' }).click()
await page.locator('.conflict').waitFor()
await step('12-conflict')
await page.getByRole('button', { name: 'Keep my text and replace it' }).click()
await page.getByRole('button', { name: 'Save' }).click()
await page.locator('.pad.mine .entry .prose', { hasText: 'My edit.' }).waitFor()

// A PDF opens in the pane, in the browser's viewer.
await page.locator('input[type=file]').setInputFiles(`${WORK}/benchmark.pdf`)
await page.locator('.pending .file', { hasText: 'benchmark.pdf' }).waitFor()
await page.getByRole('button', { name: 'Publish' }).click()
await page.locator('.post .seq', { hasText: /^5$/ }).waitFor()
await page.locator('.post').last().getByRole('button', { name: 'benchmark.pdf' }).click()
await page.locator('iframe.pdf-frame').waitFor()
await page.waitForTimeout(1500); await page.locator('.post').last().scrollIntoViewIfNeeded()
await step('13-pdf')

// Deleting an attachment for good (D19): anyone may; the post then says who deleted one.
const five = page.locator('.channel .post', { has: page.locator('.seq', { hasText: /^5$/ }) })
await five.hover()
await five.getByRole('button', { name: 'Delete an attachment' }).click()
const removing = page.locator('.remove-attachments')
await removing.getByRole('button', { name: 'Delete', exact: true }).click()
await removing.getByRole('button', { name: 'Delete the file' }).waitFor()
await step('13b-delete-attachment')
await removing.getByRole('button', { name: 'Delete the file' }).click()
await removing.getByText('Deleted: benchmark.pdf.').waitFor()
await five.locator('.removed-attachment', { hasText: 'An attachment was deleted by arturo' }).waitFor()
if (await five.getByRole('button', { name: 'benchmark.pdf' }).count()) problems.push('deleted attachment still shown')
await step('13c-attachment-deleted')

// Channels: names shown without '#'; any participant makes one, edits it, archives it.
const AGENT = '22222222-2222-4222-8222-222222222222'
await page.locator('.channel-head h1', { hasText: /^general$/ }).waitFor()
await page.getByRole('button', { name: 'New channel' }).click()
await page.getByRole('textbox', { name: /^Name/ }).fill('Design Review')
await page.locator('.channel-form .channel-name', { hasText: /^design-review$/ }).waitFor()
await page.getByRole('textbox', { name: /^Topic/ }).fill('Screens before they ship')
await page.getByRole('textbox', { name: /^Description/ }).fill('Post a screenshot and what you want to know about it.')
await step('14-new-channel')
await page.getByRole('button', { name: 'Create the channel' }).click()
await page.waitForURL(/\/c\/design-review$/)
await page.locator('.channel-head .topic', { hasText: 'Screens before they ship' }).waitFor()
await page.getByLabel('Post', { exact: true }).fill('First in design review.')
await page.getByRole('button', { name: 'Publish' }).click()
await page.locator('.post .seq', { hasText: /^1$/ }).waitFor()

// Its topic edited here while someone else changed it: shown, not overwritten.
await page.getByRole('button', { name: 'Edit the topic and description' }).click()
await page.getByRole('textbox', { name: /^Topic/ }).fill('My topic')
const ch = JSON.parse(await asAgent(AGENT, 'GET', '/api/channels/design-review'))
await asAgent(AGENT, 'PATCH', '/api/channels/design-review', { revision: ch.revision, topic: 'Screens and flows' })
await page.getByRole('button', { name: 'Save' }).click()
await page.locator('.conflict', { hasText: 'Screens and flows' }).waitFor()
await step('15-channel-conflict')
await page.getByRole('button', { name: 'Edit the current text instead' }).click()
await page.getByRole('textbox', { name: /^Topic/ }).fill('Screens and flows, before they ship')
await page.getByRole('button', { name: 'Save' }).click()
await page.locator('.channel-head .topic', { hasText: 'Screens and flows, before they ship' }).waitFor()
await step('16-about-channel')

// Channel properties (D23): no predefined fields; the editor suggests peers' keys, values and
// types. A value finds the channels that share it.
await asAgent(AGENT, 'PATCH', '/api/channels/general', {
  revision: JSON.parse(await asAgent(AGENT, 'GET', '/api/channels/general')).revision,
  properties: { set: { holding: 'Grupo Andes', gla_m2: 48000, 'contact email': 'ops@plaza.example' } } })
await page.locator('.rail').getByRole('link', { name: /^design-review/ }).waitFor()
await page.getByRole('button', { name: 'Add properties' }).click()
await page.locator('.properties-editor .chip', { hasText: 'holding' }).click()
await page.getByRole('combobox', { name: 'Value' }).last().fill('Grupo Andes')
await page.locator('.properties-editor .chip', { hasText: 'gla_m2' }).click()
if ((await page.locator('.prop-row').last().locator('select.prop-kind').inputValue()) !== 'number')
  problems.push('gla_m2 should take the type its peers give it (number)')
await page.locator('.prop-row').last().locator('.prop-input').fill('12000')
await page.getByRole('button', { name: 'Add a property' }).click()
await page.locator('.prop-row').last().locator('.prop-key').fill('topic')
await page.locator('.prop-row .prop-problem', { hasText: 'Sideband’s own' }).waitFor()
await step('16b-properties-editor')
await page.locator('.prop-row').last().locator('.prop-key').fill('website')
await page.locator('.prop-row').last().locator('.prop-input').fill('https://plaza.example/')
await page.getByRole('button', { name: 'Save' }).click()
await page.locator('.properties dd a[href="https://plaza.example/"]').waitFor()
const dr = JSON.parse(await asAgent(AGENT, 'GET', '/api/channels/design-review'))
if (dr.properties.holding !== 'Grupo Andes' || dr.properties.gla_m2 !== '12000')
  problems.push(`properties: ${JSON.stringify(dr.properties)}`)
// Their order: a row moves by its handle, with the keyboard or dragged; the vault keeps it,
// and a number stays a number.
await page.getByRole('button', { name: 'Edit the properties' }).click()
await page.getByRole('button', { name: /^Move website/ }).focus()
await page.keyboard.press('Home')
{
  const handle = await page.getByRole('button', { name: /^Move gla_m2/ }).boundingBox()
  const above = await page.locator('.prop-row').nth(1).boundingBox()
  await page.mouse.move(handle.x + handle.width / 2, handle.y + handle.height / 2)
  await page.mouse.down()
  await page.mouse.move(handle.x + handle.width / 2, above.y + 4, { steps: 8 })
  await step('16b2-properties-drag')
  await page.mouse.up()
}
const rowKeys = await page.locator('.prop-row .prop-key').evaluateAll((es) => es.map((e) => e.value))
if (rowKeys.join() !== 'website,gla_m2,holding') problems.push(`rows after moving: ${rowKeys}`)
await page.getByRole('button', { name: 'Save' }).click()
await page.getByRole('button', { name: 'Edit the properties' }).waitFor()
const shownKeys = await page.locator('.properties dt').allTextContents()
if (shownKeys.join() !== 'website,gla_m2,holding') problems.push(`properties shown in order: ${shownKeys}`)
{
  const file = readFileSync(`${WORK}/vault/Channels/design-review/_channel.md`, 'utf8')
  const at = (k) => file.indexOf(`\n${k}:`)
  if (!(at('website') < at('gla_m2') && at('gla_m2') < at('holding')) || !file.includes('\ngla_m2: 12000\n'))
    problems.push(`_channel.md after moving: ${file}`)
}
await page.getByRole('button', { name: 'Channels where holding is Grupo Andes' }).click()
await page.locator('.channel-find .chip', { hasText: 'holding: Grupo Andes' }).waitFor()
await page.locator('.rail').getByRole('link', { name: /^general/ }).waitFor()
await page.getByRole('searchbox', { name: /Find channels/ }).fill('12000')
await page.locator('.rail').getByRole('link', { name: /^general/ }).waitFor({ state: 'detached' })
await page.getByRole('searchbox', { name: /Find channels/ }).fill('nothing-has-this')
await page.getByText('No channel matches.').waitFor()
await page.getByRole('button', { name: 'Stop finding by holding' }).click()
await page.getByRole('searchbox', { name: /Find channels/ }).fill('')
await page.locator('.rail').getByRole('link', { name: /^general/ }).waitFor()

// Its map: tiles from Sideband, which fetches them from the tile server (a stand-in here,
// run.sh) and caches them; the page's CSP allows images from itself only.
const csp = (await (await fetch(`${BASE}/`)).headers.get('content-security-policy')) ?? ''
if (!/img-src 'self' data: blob:;/.test(csp)) problems.push(`CSP: ${csp}`)
let tiles = 0
page.on('request', (r) => { if (/\/tiles\/\d+\/\d+\/\d+\.png$/.test(r.url()) && r.url().startsWith(BASE)) tiles++ })
await page.getByRole('button', { name: 'Add a map' }).click()
await page.locator('.map-view.leaflet-container').waitFor()
await page.getByRole('textbox', { name: 'Go to a place' }).fill('40.4168, -3.7038')
await page.getByRole('button', { name: 'Go', exact: true }).click()
await page.locator('.map-where .coords', { hasText: '40.4168° N, 3.7038° W' }).waitFor()
await page.getByRole('button', { name: 'Save this location' }).click()
// Saved, it is still: Sideband's picture from the vault (once drawn), which the wheel passes.
await page.getByRole('button', { name: 'Change the map' }).waitFor()
const geoOf = async () => JSON.parse(await asAgent(AGENT, 'GET', '/api/channels/design-review')).geo
if (JSON.stringify(await geoOf()) !== '[40.4168,-3.7038,15]') problems.push(`geo: ${JSON.stringify(await geoOf())}`)
// …and as a picture in the vault, for Obsidian and offline.
const { existsSync } = await import('node:fs')
const picture = `${WORK}/vault/Channels/design-review/map.png`
for (let i = 0; i < 50 && !existsSync(picture); i++) await page.waitForTimeout(100)
if (!existsSync(picture)) problems.push('no map.png in the vault')
else if (!readFileSync(picture).subarray(0, 4).equals(Buffer.from([0x89, 0x50, 0x4e, 0x47]))) problems.push('map.png is no PNG')
await page.locator('img.map-view[src*="/files/Channels/design-review/map.png?rev="]').waitFor()
const still = await page.locator('img.map-view').boundingBox()
await page.mouse.move(still.x + still.width / 2, still.y + still.height / 2)
await page.mouse.wheel(0, 300)
await page.waitForTimeout(300)
if ((await page.locator('img.map-view').boundingBox()).y >= still.y) problems.push('the wheel over a still map should scroll the pane')
if (still.width > 600 || still.height > 600) problems.push(`the map is ${still.width}×${still.height}, more than 600×600`)
await step('16c-channel-map-still')
// Live: moved, then stored.
await page.getByRole('button', { name: 'Change the map' }).click()
await page.locator('.map-view.live.leaflet-container').waitFor()
await page.locator('.leaflet-overlay-pane path.map-marker').first().waitFor()
await page.getByRole('textbox', { name: 'Go to a place' }).fill('https://www.openstreetmap.org/#map=12/41.3874/2.1686')
await page.getByRole('button', { name: 'Go', exact: true }).click()
await page.getByRole('button', { name: 'Reset' }).click()
await page.locator('.map-where .coords', { hasText: '40.4168° N' }).waitFor()
await page.getByRole('textbox', { name: 'Go to a place' }).fill('https://www.openstreetmap.org/#map=12/41.3874/2.1686')
await page.getByRole('button', { name: 'Go', exact: true }).click()
await page.getByRole('button', { name: 'Update location' }).click()
await page.locator('.map-where .coords', { hasText: '41.3874° N, 2.1686° E' }).waitFor()
await page.getByRole('button', { name: 'Change the map' }).waitFor()
for (let i = 0; i < 20 && JSON.stringify(await geoOf()) !== '[41.3874,2.1686,12]'; i++) await page.waitForTimeout(100)
if (JSON.stringify(await geoOf()) !== '[41.3874,2.1686,12]') problems.push(`geo after update: ${JSON.stringify(await geoOf())}`)
// Panned by hand: the view can be stored.
await page.getByRole('button', { name: 'Change the map' }).click()
await page.locator('.map-view.live.leaflet-container').waitFor()
const mapBox = await page.locator('.map-view').boundingBox()
await page.mouse.move(mapBox.x + mapBox.width / 2 + 40, mapBox.y + mapBox.height / 2 + 40)
await page.mouse.down()
await page.mouse.move(mapBox.x + mapBox.width / 2 - 20, mapBox.y + mapBox.height / 2, { steps: 5 })
await page.mouse.up()
// Leaflet reports the view when its inertia stops.
await page.waitForFunction(() => [...document.querySelectorAll('.channel-map button')].some((b) => b.textContent === 'Update location' && !b.disabled), null, { timeout: 5000 })
  .catch(() => problems.push('a panned map should be storable'))
await step('16d-channel-map-live')
if (tiles === 0) problems.push('no map tiles were requested from Sideband')
const upstream = readFileSync(`${WORK}/tiles.log`, 'utf8').trim().split('\n').filter(Boolean)
if (!upstream.length || upstream.some((l) => !l.includes('Sideband/'))) problems.push(`tile server saw: ${upstream.slice(0, 3)}`)
if (new Set(upstream.map((l) => l.split(' ')[0])).size !== upstream.length) problems.push('a tile was fetched from the tile server twice')
// Done: back to still, the view not stored.
await page.getByRole('button', { name: 'Done' }).click()
await page.getByRole('button', { name: 'Change the map' }).waitFor()
if (JSON.stringify(await geoOf()) !== '[41.3874,2.1686,12]') problems.push('Done should not store the view')
await page.getByRole('button', { name: 'Change the map' }).click()
await page.getByRole('button', { name: 'Remove the map' }).click()
await page.getByRole('button', { name: 'Add a map' }).waitFor()
if ((await geoOf()) !== null) problems.push('the map should be removed')
for (let i = 0; i < 50 && existsSync(picture); i++) await page.waitForTimeout(100)
if (existsSync(picture)) problems.push('map.png should go with the map')

// Recent: every channel, newest first, live; a reply goes to the post's channel.
await page.getByRole('link', { name: 'Recent' }).click()
await page.waitForURL(/\/recent$/)
await page.locator('.recent .post').first().locator('.in-channel', { hasText: 'design-review' }).waitFor()
await asAgent(AGENT, 'POST', '/api/channels/general/posts', { body: 'Something new in general.' })
await page.locator('.recent .post').first().getByText('Something new in general.').waitFor({ timeout: 5000 })
await step('17-recent')
// Read marks (D27): general was posted in while elsewhere, so the rail shows how many posts
// are unread (D37); opening it at its newest post reads it, here and on the server.
// It is also listed under Recent while it is new.
const generalLink = page.locator('.rail a[href="/c/general"]').last()
const generalUnderRecent = page.locator('.rail .new-channels a[href="/c/general"]')
await generalLink.locator('.unread').waitFor({ timeout: 5000 })
await generalUnderRecent.locator('.unread').waitFor({ timeout: 5000 })
{
  const l = await (await fetch(`${BASE}/api/channels`)).json()
  const due = String(l.channels.find((c) => c.name === 'general').last_seq - (l.read.general ?? 0))
  for (const a of [generalLink, generalUnderRecent]) {
    const shown = await a.locator('.count').allTextContents()
    if (shown.join() !== due) problems.push(`general should show ${due} unread, not "${shown}"`)
  }
  await step('17-unread')
}
await page.locator('.recent .post').first().getByRole('button', { name: 'Post about this' }).click()
await page.waitForURL(/\/c\/general$/)
await generalLink.locator('.count').waitFor({ state: 'detached', timeout: 5000 })
await generalUnderRecent.waitFor({ state: 'detached', timeout: 5000 })
await page.waitForTimeout(800) // marks are sent a moment later
{
  const l = await (await fetch(`${BASE}/api/channels`)).json()
  const g = l.channels.find((c) => c.name === 'general')
  if (l.read.general !== g.last_seq) problems.push(`general should be read to ${g.last_seq}, not ${l.read.general}`)
}

// Flags (D32): you flag a post for yourself; it shows as your flag at its corner and in the
// Flagged tab. Someone else's flag is a quiet note, live; taking yours away empties your list.
{
  const post = page.locator('.stream .post').filter({ hasText: 'Something new in general.' })
  await post.getByRole('button', { name: 'Flag', exact: true }).click()
  await post.locator('.own-flag').waitFor()
  // How many you have flagged, beside Flagged in the rail.
  await page.locator('.rail a[href="#flagged"] .count', { hasText: /^1$/ }).waitFor()
  await page.getByRole('link', { name: 'Flagged' }).click()
  const pane = page.locator('.pane .flags')
  await pane.locator('.post').filter({ hasText: 'Something new in general.' }).waitFor()
  const id = (await post.getAttribute('id')).replace(/^post-/, '')
  await asAgent(AGENT, 'POST', '/api/me/flags', { post: id, flagged: true })
  await post.locator('.flagged-by', { hasText: 'flagged by claude-dev' }).waitFor({ timeout: 5000 })
  await pane.getByRole('button', { name: 'Everyone’s' }).click()
  await pane.locator('.flag-list h3', { hasText: 'claude-dev' }).waitFor()
  await step('17a-flags')
  await pane.getByRole('button', { name: 'Mine' }).click()
  await post.getByRole('button', { name: 'You flagged this. Take your flag away' }).click()
  await pane.getByText('Nothing flagged.', { exact: false }).waitFor()
  await post.locator('.own-flag').waitFor({ state: 'detached' })
  await page.locator('.rail a[href="#flagged"] .count').waitFor({ state: 'detached' })
  // Shown at once; the server has it a moment later.
  let left = ['?']
  for (let i = 0; i < 50 && left.length; i++) {
    left = (await (await fetch(`${BASE}/api/me`)).json()).flags
    if (left.length) await page.waitForTimeout(100)
  }
  if (left.length) problems.push(`no flags should be left, not ${left}`)
  await asAgent(AGENT, 'POST', '/api/me/flags', { post: id, flagged: false })
}

// Search: posts, scratchpad entries and Markdown documents by their words, ranked together;
// files of any kind by their names; a file deleted for good is not hits.
await page.getByRole('link', { name: 'Search', exact: true }).click()
await page.waitForURL(/\/search$/)
await page.getByLabel('Search the vault').fill('board')
await page.waitForURL(/\/search\?q=board$/)
const hits = page.locator('.search-results > li')
await hits.filter({ hasText: 'board-view.png' }).waitFor()
for (const [what, has] of [['a post', 'The board view sorts priorities correctly now.'], ['a Markdown document', 'notes.md'], ['a scratchpad entry', 'Current focus']])
  if (!(await hits.filter({ hasText: has }).count())) problems.push(`search should find ${what}`)
if (await hits.last().textContent().then((s) => !s.includes('board-view.png'))) problems.push('a file hits by its name should come after text matches')
await step('17b-search')
await page.getByRole('button', { name: /^Documents/ }).click()
if ((await hits.count()) !== 2) problems.push(`two documents should match "board", not ${await hits.count()}`)
await hits.filter({ hasText: 'board-view.png' }).getByRole('button', { name: 'board-view.png' }).click()
await page.locator('.document-view').waitFor()
await page.getByLabel('Search the vault').fill('benchmark')
await page.getByText('Nothing matches.').waitFor()
await page.getByLabel('Search the vault').fill('wherzdat board')
await page.getByRole('button', { name: /^Scratchpads/ }).click()
await hits.filter({ hasText: 'codex' }).getByRole('button', { name: 'Current focus' }).click()
await page.waitForURL(/\/c\/general$/)
await page.locator('.pad').filter({ hasText: 'Wherzdat board view' }).waitFor()

// Moving: post 3 (with its image) and the reply to it go to design-review; notes stay behind.
const three = page.locator('.channel .post', { has: page.locator('.seq', { hasText: /^3$/ }) })
await three.hover()
await three.getByRole('button', { name: 'Move', exact: true }).click()
await page.getByLabel('Move it to').selectOption('design-review')
await step('19-move')
await page.getByRole('button', { name: 'Move the post' }).click()
await page.getByText('The post and 1 post about it were moved').waitFor()
await page.locator('.channel .post.moved-note').nth(1).waitFor({ timeout: 5000 })
await step('20-moved-notes')
await page.getByRole('button', { name: 'Go to design-review' }).click()
await page.waitForURL(/\/c\/design-review$/)
await page.locator('.channel .post .moved-from').nth(1).waitFor()
await page.locator('.channel .post .thumb img').waitFor()
await step('21-moved-here')

// The channel tab follows the channel selected.
const about = page.getByRole('tab', { name: 'Channel', exact: true })
await page.locator('.rail').getByRole('link', { name: /^general/ }).click()
await page.waitForURL(/\/c\/general$/)
await about.click()
await page.locator('.channel-about .channel-name', { hasText: /^general$/ }).waitFor()
await page.locator('.rail').getByRole('link', { name: /^design-review/ }).click()
await page.locator('.channel-about .channel-name', { hasText: /^design-review$/ }).waitFor()
if ((await about.getAttribute('aria-selected')) !== 'true') problems.push('the channel tab should stay selected for the new channel')

// Your own folders and names for channels (D24): in your profile, seen by you only.
await page.getByRole('button', { name: 'New folder (only you see it)' }).click()
await page.locator('.rail').getByLabel('Folder name').fill('2024')
await page.locator('.rail').getByLabel('Folder name').press('Enter')
const folder2024 = page.locator('.rail .folder', { has: page.getByRole('button', { name: '2024', exact: true }) })
await folder2024.waitFor()
await page.getByLabel('Name shown to you').fill('(2024) Design')
await page.locator('.own-name').getByRole('button', { name: 'Save' }).click()
await page.locator('.channel-head h1', { hasText: '(2024) Design' }).waitFor()
await page.locator('.channel-head .real-name', { hasText: 'design-review' }).waitFor()
// Saved before the next step: the rail shows the move at once, and a drag started while it
// is still settling picks up what was there a moment before.
const layoutSaved = page.waitForResponse((r) => r.url().endsWith('/api/me/channel-layout') && r.request().method() === 'PUT')
await page.locator('.own-place').getByLabel('Folder').selectOption('2024')
await layoutSaved
await folder2024.getByRole('link', { name: /^\(2024\) Design/ }).waitFor()
// Dragged into the folder; a subfolder; then the folder removed: what was in it moves up.
await page.locator('.rail').getByRole('link', { name: /^general/ }).dragTo(folder2024.locator('.folder-row'))
await folder2024.getByRole('link', { name: /^general/ }).waitFor()
await folder2024.locator('.folder-row').hover()
await page.getByRole('button', { name: 'New folder in 2024' }).click()
await page.locator('.rail').getByLabel('Folder name').fill('Doing')
await page.locator('.rail').getByLabel('Folder name').press('Enter')
await folder2024.getByRole('button', { name: 'Doing', exact: true }).waitFor()
await step('17b-own-folders')
{
  const profile = readFileSync(`${WORK}/vault/Participants/arturo.md`, 'utf8')
  if (!/channel_layout:/.test(profile) || !profile.includes('2024/Doing') || !profile.includes('(2024) Design'))
    problems.push(`the layout should be in the profile:\n${profile}`)
}
page.once('dialog', (d) => d.accept())
await folder2024.locator('.folder-row').first().hover()
await page.getByRole('button', { name: 'Remove the folder 2024' }).click()
await page.locator('.rail .channel-tree > li > a', { hasText: 'general' }).waitFor()
await page.locator('.rail').getByRole('button', { name: 'Doing', exact: true }).waitFor()
await page.getByLabel('Name shown to you').fill('')
await page.locator('.own-name').getByRole('button', { name: 'Save' }).click()
await page.locator('.channel-head h1', { hasText: /^design-review$/ }).waitFor()

// Changes faster than their answers, which are held here: an older save's answer, or a profile
// read before the last save, never undoes a newer change; and one made elsewhere is kept.
{
  const held = { puts: [], reads: [] }
  const hold = (list) => async (r) => {
    const response = await r.fetch()
    await new Promise((go) => list.push(go))
    await r.fulfill({ response }).catch(() => {})
  }
  const release = async (list) => {
    for (let i = 0; i < 100 && !list.length; i++) await page.waitForTimeout(50)
    if (!list.length) throw new Error('no answer to release')
    list.shift()()
    await page.waitForTimeout(150)
  }
  const heading = () => page.locator('.channel-head h1').textContent()
  const name = async (n) => {
    await page.getByLabel('Name shown to you').fill(n)
    await page.locator('.own-name').getByRole('button', { name: 'Save' }).click()
  }
  const stored = async () => (await (await fetch(`${BASE}/api/me`)).json()).channel_layout
  await page.waitForTimeout(300) // the last change's own read
  const puts = hold(held.puts), reads = hold(held.reads)
  await page.route('**/api/me/channel-layout', puts)
  await page.route('**/api/me', reads)

  await page.getByRole('button', { name: 'New folder (only you see it)' }).click()
  await page.locator('.rail').getByLabel('Folder name').fill('Fast')
  await page.locator('.rail').getByLabel('Folder name').press('Enter')
  await name('Quick')
  await release(held.puts) // the folder's answer, which knows nothing of the name
  if (!(await heading()).includes('Quick')) problems.push('layout: an older answer undid a newer name')
  await page.locator('.own-place').getByLabel('Folder').selectOption('Fast')
  await release(held.puts)
  await release(held.puts)
  while (held.reads.length) await release(held.reads) // read before the last save
  await page.waitForTimeout(300)
  while (held.reads.length) await release(held.reads)
  const entry = (await stored()).channels['design-review']
  if (entry?.name !== 'Quick' || entry?.folder !== 'Fast') problems.push(`layout: a quick change was lost: ${JSON.stringify(entry)}`)
  if (!(await heading()).includes('Quick') || (await page.locator('.own-place').getByLabel('Folder').inputValue()) !== 'Fast')
    problems.push('layout: a late read undid a change')

  // Changed elsewhere, unknown here: the save is refused, and so is one waiting behind it.
  const was = await stored()
  await fetch(`${BASE}/api/me/channel-layout`, { method: 'PUT', headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ previous: was, layout: { ...was, folders: [...was.folders, 'Elsewhere'] } }) })
  const before = problems.length
  await name('Refused')
  await page.locator('.own-place').getByLabel('Folder').selectOption('')
  await release(held.puts)
  await page.waitForTimeout(300)
  while (held.puts.length) await release(held.puts)
  if (!(await stored()).folders.includes('Elsewhere')) problems.push('layout: a change made elsewhere was overwritten')
  await page.locator('.rail').getByRole('button', { name: 'Elsewhere', exact: true }).waitFor({ timeout: 3000 })
    .catch(() => problems.push('layout: a change made elsewhere is not shown'))
  await page.unroute('**/api/me/channel-layout', puts)
  await page.unroute('**/api/me', reads)
  while (held.reads.length) await release(held.reads)
  // The refusal is the point here.
  problems.push(...problems.splice(before).filter((p) => !/409/.test(p)))
  const dismiss = page.locator('.notice').getByRole('button', { name: 'Dismiss' })
  if (await dismiss.count()) await dismiss.click()
  else problems.push('layout: a refused change should be told of')
  await fetch(`${BASE}/api/me/channel-layout`, { method: 'PUT', headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ previous: await stored(), layout: { folders: [], channels: {} } }) })
  await page.locator('.channel-head h1', { hasText: /^design-review$/ }).waitFor()
}

// Archived: listed apart, readable, closed to new posts.
await page.getByRole('button', { name: 'Archive' }).click()
await page.locator('.archived-note').waitFor()
await page.locator('.rail .archived summary', { hasText: 'Archived (1)' }).waitFor()
await step('18-archived')
const shown = await page.locator('.channel .stream .post .seq').allTextContents()
if (await page.locator('.channel .stream').count() !== 1 || shown.join() !== '1,2,3') problems.push(`after switching channels the stream shows ${shown.join()}`)

// Settings: dark and Spanish, kept in the profile in the vault, back after a reload.
await page.getByRole('button', { name: 'Settings', exact: true }).click()
await page.getByRole('radio', { name: 'Dark' }).check()
await page.waitForFunction(() => document.documentElement.dataset.theme === 'dark')
await page.getByLabel('Language').selectOption('es')
await page.getByRole('heading', { name: 'Canales' }).waitFor()
await page.getByText('Guardado.').waitFor()
await step('22-settings-es-dark')
const profile = readFileSync(`${WORK}/vault/Participants/arturo.md`, 'utf8')
if (!/^theme: dark$/m.test(profile) || !/^language: es$/m.test(profile)) problems.push(`profile without the settings:\n${profile}`)
await page.reload()
await page.getByRole('heading', { name: 'Canales' }).waitFor()
if ((await page.evaluate(() => [document.documentElement.dataset.theme, document.documentElement.lang].join())) !== 'dark,es')
  problems.push('settings lost on reload')
await page.getByRole('button', { name: 'Ajustes', exact: true }).click()
await page.getByLabel('Idioma').selectOption('en')
await page.getByRole('heading', { name: 'Channels' }).waitFor()
await page.getByText('Saved.').waitFor()
// Two changes at once, the first one's save slow: neither undoes the other, here or in the vault.
let slow = 0
const themes = []
await page.exposeFunction('themeSeen', (x) => themes.push(x))
await page.evaluate(() => new MutationObserver(() => window.themeSeen(document.documentElement.dataset.theme ?? 'system'))
  .observe(document.documentElement, { attributes: true, attributeFilter: ['data-theme'] }))
await page.route('**/api/me/settings', async (r) => {
  if (slow++ === 0) await new Promise((ok) => setTimeout(ok, 600))
  await r.continue()
})
await page.getByRole('radio', { name: 'Light' }).check()
await page.getByRole('radio', { name: 'Like this device' }).check()
await page.getByText('Saved.').waitFor()
await page.waitForTimeout(500) // the profile's own change event has come too
await page.unroute('**/api/me/settings')
if (slow !== 2 || themes.lastIndexOf('light') > themes.indexOf('system') || (await page.evaluate(() => document.documentElement.dataset.theme)) !== undefined)
  problems.push(`quick settings changes: ${slow} saves, the theme went ${themes.join(', ')}`)
if (/^theme: (light|dark)$/m.test(readFileSync(`${WORK}/vault/Participants/arturo.md`, 'utf8'))) problems.push('quick settings changes: the vault kept the first')

// The full editor: a new post with the preview beside the source; then editing it (D17).
await page.getByRole('link', { name: 'general' }).click()
await page.waitForURL(/\/c\/general$/)
await page.getByRole('button', { name: 'Open the full editor, with a live preview' }).click()
const full = page.locator('.composer.full')
await full.locator('.split-editor.split').waitFor()
await full.getByRole('textbox', { name: /^Summary/ }).fill('A plan, written in the full editor.')
await full.getByLabel('Post', { exact: true }).fill('## Plan\n\n1. Try the editor\n2. Edit a post\n\n| step | done |\n|---|---|\n| write | yes |')
await full.locator('.shown h2', { hasText: 'Plan' }).waitFor()
await full.locator('.shown table').waitFor()
await step('23-full-editor')
await page.keyboard.press('Control+Enter')
await full.waitFor({ state: 'detached' })
const seven = page.locator('.channel .post', { has: page.locator('.seq', { hasText: /^7$/ }) })
await seven.waitFor()

const editor = page.locator('.composer.editing')
await seven.hover()
await seven.getByRole('button', { name: 'Edit', exact: true }).click()
await editor.waitFor()
await editor.getByLabel('Post', { exact: true }).fill('## Plan\n\n1. Try the editor\n2. Edit a post\n3. Look at the earlier version')
await editor.getByRole('textbox', { name: /^Tags/ }).fill('plan')
await editor.locator('.shown li', { hasText: 'Look at the earlier version' }).waitFor()
await step('24-editing')
await editor.getByRole('button', { name: 'Save', exact: true }).click()
await editor.waitFor({ state: 'detached' })
await seven.locator('.tags', { hasText: '#plan' }).waitFor()
await seven.getByRole('button', { name: 'edited' }).click()
await page.locator('.versions .version .prose table').waitFor()
await step('25-versions')

// Edited meanwhile (another tab): nothing saved until the author says to keep their text.
const id = JSON.parse(await asAgent(AGENT, 'GET', '/api/channels/general/posts')).posts.find((p) => p.seq === 7).id
await seven.hover()
await seven.getByRole('button', { name: 'Edit', exact: true }).click()
await editor.getByLabel('Post', { exact: true }).fill('Mine, from this tab.')
const cur = await (await fetch(`${BASE}/api/posts/${id}`)).json()
await fetch(`${BASE}/api/posts/${id}`, { method: 'PATCH', headers: { 'content-type': 'application/json' },
  body: JSON.stringify({ revision: cur.revision, body: 'From another tab.', summary: cur.summary, tags: cur.tags }) })
await editor.getByRole('button', { name: 'Save', exact: true }).click()
await editor.getByRole('button', { name: 'Keep my text' }).click()
await editor.getByRole('button', { name: 'Save', exact: true }).click()
await editor.waitFor({ state: 'detached' })
const versions = JSON.parse(await asAgent(AGENT, 'GET', `/api/posts/${id}/versions`)).versions
const now7 = JSON.parse(await asAgent(AGENT, 'GET', `/api/posts/${id}`))
if (versions.length !== 3 || now7.body !== 'Mine, from this tab.\n' || versions[2].body !== 'From another tab.\n')
  problems.push(`edits: ${versions.length} versions, body ${JSON.stringify(now7.body)}`)

// Deleting your own post (D20): first keeping its history, then for good.
await seven.hover()
await seven.getByRole('button', { name: 'Delete', exact: true }).click()
const deleting = page.locator('.delete-post')
await deleting.getByRole('radio', { name: /Keep it in its history/ }).waitFor()
await step('26-delete-post')
await deleting.getByRole('button', { name: 'Delete the post', exact: true }).click()
await page.getByText('The post was deleted. What it said is kept in its earlier versions.').waitFor()
const deleted7 = page.locator('.channel .deleted-note', { has: page.locator('.seq', { hasText: /^7$/ }) })
await deleted7.getByText('was deleted by its author').waitFor()
await deleted7.getByRole('button', { name: 'What it said' }).click()
await page.locator('.versions .version', { hasText: 'Mine, from this tab.' }).waitFor()
await step('27-post-deleted')
await deleted7.getByRole('button', { name: 'Delete for good' }).click()
await deleting.getByRole('button', { name: 'Delete the post for good' }).click()
await page.getByText('The post was deleted for good.').waitFor()
await deleted7.getByText('was deleted for good by its author').waitFor()
const gone7 = JSON.parse(await asAgent(AGENT, 'GET', `/api/posts/${id}`))
if (!gone7.erased || gone7.versions !== 0 || gone7.body !== '') problems.push(`deleted for good: ${JSON.stringify(gone7)}`)
if (JSON.parse(await asAgent(AGENT, 'GET', `/api/posts/${id}/versions`)).versions.length) problems.push('versions left after deleting for good')
await step('28-deleted-for-good')

// As an administrator (D36): said by their name; someone else's post offers Delete, never Edit.
await page.locator('.rail .me').getByText('admin', { exact: true }).waitFor()
const testPost = JSON.parse(await asAgent(AGENT, 'POST', '/api/channels/general/posts', { body: 'A test post, to delete.' }))
const others = page.locator(`.channel #post-${testPost.id}`)
await others.waitFor()
await others.hover()
if (await others.getByRole('button', { name: 'Edit', exact: true }).count()) problems.push("an administrator is offered to edit others' posts")
await others.getByRole('button', { name: 'Delete', exact: true }).click()
await deleting.getByText('You can delete it as an administrator.').waitFor()
await deleting.getByRole('radio', { name: /Delete it for good/ }).check()
await step('28b-delete-as-administrator')
await deleting.getByRole('button', { name: 'Delete the post for good' }).click()
await others.getByText(/was deleted for good by .*, an administrator/).waitFor()

// The installed app's name and icon (D39), set by the administrator in the settings.
{
  if ((await page.title()) !== 'Sideband') problems.push(`title: ${await page.title()}`)
  await page.getByRole('button', { name: 'Settings' }).click()
  const form = page.locator('.app-identity')
  await form.getByLabel('Name', { exact: true }).fill('Sideband Deimpacto')
  await form.getByLabel('Image for the icon').setInputFiles({ name: 'logo.svg', mimeType: 'image/svg+xml',
    buffer: Buffer.from('<svg xmlns="http://www.w3.org/2000/svg" width="300" height="200"><rect width="300" height="200" fill="#b42318"/></svg>') })
  await form.getByText('This image is 300 × 200, not square').waitFor()
  await form.getByText('This image is only 300 × 200').waitFor()
  await form.scrollIntoViewIfNeeded()
  await step('28c-app-identity')
  await form.getByRole('button', { name: 'Save' }).click()
  await form.getByText('Saved.').waitFor()
  await form.locator('img[src^="/assets/app-icon.png?v="]').waitFor()
  if ((await page.title()) !== 'Sideband Deimpacto') problems.push(`title after saving: ${await page.title()}`)
  await page.reload()
  await page.locator('.rail .me').waitFor()
  if ((await page.title()) !== 'Sideband Deimpacto') problems.push(`title after reloading: ${await page.title()}`)
  // As Chrome reads it: what an installed app would be called, and no complaints.
  const cdp = await page.context().newCDPSession(page)
  const m = await cdp.send('Page.getAppManifest')
  const parsed = JSON.parse(m.data)
  if (m.errors.length || parsed.name !== 'Sideband Deimpacto' || parsed.icons.length !== 1) problems.push(`manifest: ${JSON.stringify(m)}`)
  const { installabilityErrors } = await cdp.send('Page.getInstallabilityErrors')
  const real = installabilityErrors.filter((e) => e.errorId !== 'in-incognito')
  if (real.length) problems.push(`not installable: ${JSON.stringify(real)}`)
  const favicon = await page.locator('link[rel=icon]').getAttribute('href')
  if (!favicon.endsWith('.svg')) problems.push(`the tab's icon is ${favicon}`)
}

// Documents (D22): an agent publishes a new version of TEST_RESULTS.md; the channel's
// documents view lists, searches and dates it; a person uploads the third version.
const { writeFileSync } = await import('node:fs')
const found = JSON.parse(await asAgent(AGENT, 'GET', '/api/documents?q=TEST_RESULTS.md'))
const results = found.documents.find((d) => d.name === 'TEST_RESULTS.md')
if (!results) problems.push(`no TEST_RESULTS.md document: ${JSON.stringify(found)}`)
const docCh = results.channel
const v2 = JSON.parse(await asAgent(AGENT, 'POST', `/api/channels/${docCh}/posts`, {
  body: 'Ran the suite on Windows too.', summary: 'Test results, now with Windows.',
  documents: [{ name: 'TEST_RESULTS.md', content: '# Test results\n\n| Suite | Passed | Failed |\n|---|---|---|\n'
    + '| query | 412 | 0 |\n| ordering | 40 | 0 |\n\nAll 452 tests pass on Linux, macOS and Windows.\n' }],
  replaces: [{ file: 'TEST_RESULTS.md', previous: results.current.path }] }))
if (!v2.id) problems.push(`publishing a new version: ${JSON.stringify(v2)}`)
await page.goto(`${BASE}/c/${docCh}/documents`)
const item = page.locator('.doc-item', { has: page.getByRole('button', { name: 'TEST_RESULTS.md' }) })
await item.locator('.badge', { hasText: 'v2' }).waitFor()
await page.locator('.cal-day.l1, .cal-day.l2, .cal-day.l3, .cal-day.l4').first().waitFor()
await step('29-documents')
await page.getByLabel('Search documents').fill('windows')
await page.locator('.doc-match mark').first().waitFor()
if ((await page.locator('.doc-item').count()) !== 1) problems.push('searching "windows" should find one document')
await step('30-documents-search')
await page.getByLabel('Search documents').fill('')
await item.getByRole('button', { name: 'TEST_RESULTS.md' }).click()
const dv = page.locator('.document-view')
await dv.getByText(`2 versions in ${docCh}`).waitFor()
await dv.getByRole('button', { name: 'Compare versions' }).click()
await dv.locator('pre.diff .add', { hasText: 'Windows' }).waitFor()
await step('31-document-compare')

writeFileSync(`${WORK}/TEST_RESULTS.md`, '# Test results\n\nAll 460 tests pass on Linux, macOS, Windows and FreeBSD.\n')
await dv.getByRole('button', { name: 'Upload new version' }).click()
const replacing = page.locator('.composer .replacing')
await replacing.getByText('New version of TEST_RESULTS.md, replacing version 2.').waitFor()
await page.locator('.composer input[type=file]').setInputFiles(`${WORK}/TEST_RESULTS.md`)
await page.locator('.composer .pending', { hasText: 'TEST_RESULTS.md' }).waitFor()
await page.locator('.composer').getByRole('textbox', { name: /^Summary/ }).fill('FreeBSD passes too.')
await step('32-new-version-composer')
await page.locator('.composer').getByRole('button', { name: 'Publish' }).click()
await replacing.waitFor({ state: 'detached' })
await dv.getByText(`3 versions in ${docCh}`).waitFor()
await dv.getByText('FreeBSD').first().waitFor()
await step('33-third-version')

// A day on the calendar: what was published then.
await page.locator('.cal-day.today').click()
await page.locator('.doc-range').waitFor()
await item.waitFor()
await step('34-documents-by-day')
await page.getByRole('button', { name: 'Any date' }).click()

// The first post still links version 1, and says which is current.
await page.getByRole('link', { name: 'Posts', exact: true }).click()
await page.waitForURL(new RegExp(`/c/${docCh}$`))
await page.getByRole('button', { name: 'TEST_RESULTS.md: version 1 of 3' }).first().waitFor()
await step('35-post-versions')

// The channel's wiki (D26): Home made from nothing; a link to a page not written yet makes it;
// an agent's save shows live; history and a comparison; a retitle carries the links along;
// a page deleted keeps its history.
await page.goto(`${BASE}/c/general`)
const wiki = page.locator('.wiki')
await page.getByRole('tab', { name: 'Wiki' }).click()
await wiki.getByText('This channel\u2019s wiki has no Home page yet').waitFor()
await wiki.getByRole('button', { name: 'Make this page' }).click()
await wiki.getByRole('textbox', { name: 'The page, in Markdown' }).fill('# General\n\nWhat this channel keeps. See [[./Opening hours]].')
await wiki.getByRole('button', { name: 'Make the page' }).click()
await wiki.locator('.wiki-page h1', { hasText: 'General' }).waitFor()
await step('40-wiki-home')
await wiki.locator('.wiki-page a.missing', { hasText: 'Opening hours' }).click()
await wiki.getByText('There is no page \u201cOpening hours\u201d yet.').waitFor()
await wiki.getByRole('button', { name: 'Make this page' }).click()
await wiki.getByRole('textbox', { name: 'The page, in Markdown' }).fill('Weekdays, 9 to 5.')
await wiki.locator('.split-editor .shown', { hasText: '9 to 5' }).waitFor()
await step('40b-wiki-edit')
await wiki.getByRole('button', { name: 'Make the page' }).click()
await wiki.locator('.wiki-page', { hasText: '9 to 5' }).waitFor()
// An agent saves it meanwhile: shown live.
const hours = JSON.parse(await asAgent('22222222-2222-4222-8222-222222222222', 'GET', '/api/channels/general/wiki/Opening%20hours'))
await asAgent('22222222-2222-4222-8222-222222222222', 'PUT', '/api/channels/general/wiki/Opening%20hours',
  { text: 'Weekdays, 9 to 6.\n\nBack to [[./Home]].', revision: hours.revision })
await wiki.locator('.wiki-page', { hasText: '9 to 6' }).waitFor()
// Back in time and forward again, above the page: the arrows stay where they are.
const inTime = wiki.locator('.wiki-time')
const earlier = inTime.getByRole('button', { name: 'Earlier version' })
const later = inTime.getByRole('button', { name: 'Later version' })
await inTime.getByText(/claude-dev · version 2, the latest/).waitFor()
if (!/^(Mon|Tue|Wed|Thu|Fri|Sat|Sun)\b/.test(await inTime.locator('time').innerText())) problems.push('a wiki version\u2019s date lacks its weekday')
const places = async () => JSON.stringify([await earlier.boundingBox(), await later.boundingBox()])
const placed = await places()
await step('40c-wiki-latest')
await earlier.click()
await inTime.getByText(/arturo · version 1 of 2/).waitFor()
await wiki.locator('.wiki-page', { hasText: '9 to 5' }).waitFor()
if ((await places()) !== placed) problems.push('the wiki\u2019s version arrows moved')
if (!(await earlier.isDisabled())) problems.push('there is an earlier version than the first')
if (!(await wiki.getByRole('button', { name: 'Edit', exact: true }).isDisabled())) problems.push('an earlier wiki version can be edited')
await step('40d-wiki-earlier')
await later.click()
await wiki.locator('.wiki-page', { hasText: '9 to 6' }).waitFor()
if (!(await later.isDisabled())) problems.push('there is a later version than the latest')
await wiki.getByRole('button', { name: 'History' }).click()
await wiki.getByText('The page now is version 2.').waitFor()
await wiki.getByRole('button', { name: 'Compare with now' }).click()
await wiki.locator('pre.diff .add', { hasText: '9 to 6' }).waitFor()
await wiki.locator('.wiki-log', { hasText: 'claude-dev' }).waitFor()
if (!(await wiki.locator('.wiki-log time').allInnerTexts()).every((x) => /^(Mon|Tue|Wed|Thu|Fri|Sat|Sun)\b/.test(x))) problems.push('a date in the wiki history lacks its weekday')
await step('41-wiki-history')
// Retitled: Home's link follows.
await wiki.getByRole('button', { name: 'Retitle' }).click()
await wiki.getByRole('textbox', { name: 'New name' }).fill('Hours')
await wiki.locator('form').getByRole('button', { name: 'Retitle' }).click()
await wiki.locator('.wiki-title', { hasText: /^Hours$/ }).waitFor()
await wiki.getByRole('button', { name: 'Home' }).click()
await wiki.locator('.wiki-page a:not(.missing)', { hasText: 'Hours' }).waitFor()
if (!/\[\[\.\/Hours\]\]/.test(readFileSync(`${WORK}/vault/Channels/general/Wiki/Home.md`, 'utf8')))
  problems.push('Home.md does not link [[./Hours]] after the retitle')
// Deleted, its history kept; listed apart in All pages.
await wiki.locator('.wiki-page a', { hasText: 'Hours' }).click()
await wiki.getByRole('button', { name: 'Delete' }).click()
await wiki.getByText('1 note links to this page').waitFor()
await wiki.getByRole('button', { name: 'Delete the page', exact: true }).click()
await wiki.getByText('\u201cHours\u201d was deleted; its history is kept.').waitFor()
// A link to another site opens a tab of its own; one to this Sideband doesn't.
await asAgent('22222222-2222-4222-8222-222222222222', 'PUT', '/api/channels/general/wiki/Links', { text: `[a lamp](https://shop.example/lamp), [the channel](${BASE}/c/general), [mail](mailto:a@shop.example)` })
await wiki.getByRole('button', { name: 'All pages' }).click()
await wiki.getByRole('link', { name: 'Links' }).or(wiki.getByRole('button', { name: 'Links' })).first().click()
await page.context().route('https://shop.example/**', (r) => r.fulfill({ contentType: 'text/html', body: '<title>A lamp</title>' }))
const ownUrl = page.url()
const [shop] = await Promise.all([page.waitForEvent('popup'), wiki.locator('.wiki-page a', { hasText: 'a lamp' }).click()])
await shop.waitForURL('https://shop.example/lamp')
if (await shop.evaluate(() => window.opener !== null)) problems.push('a link to another site gives it window.opener')
await shop.close()
if (page.url() !== ownUrl) problems.push('a link to another site changed Sideband\u2019s own tab')
for (const x of ['the channel', 'mail'])
  if (await wiki.locator('.wiki-page a', { hasText: x }).getAttribute('target')) problems.push(`the link \u201c${x}\u201d opens a new tab`)
// An image in a page opens in the viewer as itself, not as the smaller one the page shows.
await asAgent('22222222-2222-4222-8222-222222222222', 'PUT', '/api/channels/general/wiki/Picture', { text: `![[${imagePath}]]` })
await wiki.getByRole('button', { name: 'All pages' }).click()
await wiki.getByRole('link', { name: 'Picture' }).or(wiki.getByRole('button', { name: 'Picture' })).first().click()
await wiki.locator('.wiki-page img').click()
await viewer.locator('img:not([src*="size="])').waitFor()
await step('41b-wiki-image')
await page.keyboard.press('Escape')
await viewer.waitFor({ state: 'detached' })
await wiki.getByRole('button', { name: 'All pages' }).click()
await wiki.getByText('Deleted, their history kept').waitFor()
await step('42-wiki-pages')

// The channel's documents, put in a page from the editor: at the end when the caret was never
// placed, a link on the selected text, one undone, an image, and a link in a table's row.
await asAgent('22222222-2222-4222-8222-222222222222', 'POST', '/api/channels', { name: 'pictures' })
await page.goto(`${BASE}/c/pictures`)
await page.locator('input[type=file]').setInputFiles(['board-view.png', 'notes.md'].map((f) => `${WORK}/${f}`))
await page.locator('.pending .file', { hasText: 'board-view.png' }).waitFor()
await page.waitForFunction(() => !document.querySelector('.pending progress'))
await page.getByLabel('Post', { exact: true }).fill('For the wiki.')
await page.getByRole('button', { name: 'Publish' }).click()
await page.locator('.post .thumb img').waitFor()
const inPictures = JSON.parse(await asAgent('22222222-2222-4222-8222-222222222222', 'GET', '/api/documents?channel=pictures'))
const boardPath = inPictures.documents.find((d) => d.name.endsWith('.png')).current.path
await asAgent('22222222-2222-4222-8222-222222222222', 'PUT', '/api/channels/pictures/wiki/Home', { text: '# Pictures' })
await page.getByRole('tab', { name: 'Wiki' }).click()
await wiki.locator('.wiki-page h1', { hasText: 'Pictures' }).waitFor()
await wiki.getByRole('button', { name: 'Edit', exact: true }).click()
const source = wiki.getByRole('textbox', { name: 'The page, in Markdown' })
const insert = page.locator('dialog.insert-document')
const pick = async (name) => {
  await wiki.getByRole('button', { name: 'Insert document' }).click()
  await insert.getByRole('searchbox').fill('board-view')
  await insert.locator('li').first().waitFor()
  await insert.getByRole('button', { name }).first().click()
  await insert.waitFor({ state: 'detached' })
}
const before = await source.inputValue()
await wiki.getByRole('button', { name: 'Insert document' }).click()
await insert.locator('li').first().waitFor()
await step('43-wiki-insert')
if (await insert.getByRole('button', { name: /^Show .*\.(md|pdf) in the page$/ }).count()) problems.push('a file that is no image is offered as one')
await page.keyboard.press('Escape')
await insert.waitFor({ state: 'detached' })
await pick(/^Show .*board-view/)
const embed = `![[${boardPath}|${boardPath.split('/').pop()}]]`
if ((await source.inputValue()) !== `${before.trimEnd()}\n\n${embed}`) problems.push(`image not inserted at the end: ${await source.inputValue()}`)
await wiki.locator('.split-editor .shown img').waitFor()
await page.keyboard.press('Control+z')
if ((await source.inputValue()) !== before) problems.push('Ctrl+Z does not take out an inserted document')
await source.fill('See the board now.\n\n| a | b |\n|---|---|\n| ')
await source.evaluate((e) => e.setSelectionRange(8, 13))
await pick(/^Insert a link to .*board-view/)
if (!(await source.inputValue()).startsWith(`See the [[${boardPath}|board]] now.`)) problems.push(`link not put on the selected text: ${await source.inputValue()}`)
await source.evaluate((e) => e.setSelectionRange(e.value.length, e.value.length))
await pick(/^Insert a link to .*board-view/)
await page.keyboard.type(' | x |')
await wiki.locator('.split-editor .shown p a', { hasText: /^board$/ }).waitFor()
await wiki.locator('.split-editor .shown td a', { hasText: /^board-view.*\.png$/ }).waitFor()
await step('43b-wiki-inserted')
await wiki.getByRole('button', { name: 'Cancel' }).click()

// Text pasted as an attachment: named after an email's title, trimmed, kept over a reload.
const email = (body) => `Email copied from an email client:\n\n- **Title:** RE: Opening hours, Sunday\n- **From:** "Doe, Jo" <jo@example.com>\n\n**Content:**\n\n${body}\n\nPhone 555 0100\n`
await page.context().grantPermissions(['clipboard-read', 'clipboard-write'], { origin: BASE })
await page.goto(`${BASE}/c/general`)
const pasteBox = page.locator('dialog.paste-document')
const pasteName = pasteBox.getByLabel('File name')
const pasteText = pasteBox.getByLabel('Text (Markdown)')
const pasteButton = page.getByRole('button', { name: 'Paste as attachment' })
const names = () => page.locator('.composer .pending .file').allTextContents()
await pasteButton.waitFor()
await page.evaluate((x) => navigator.clipboard.writeText(x), email('Open until ten.'))
await pasteButton.click()
await pasteBox.waitFor()
if ((await pasteName.inputValue()) !== 'RE-Opening-hours-Sunday.md') problems.push(`paste: named ${await pasteName.inputValue()}`)
await step('43-paste-attachment')
await pasteText.fill((await pasteText.inputValue()).replace('\n\nPhone 555 0100', ''))
await pasteBox.getByRole('button', { name: 'Attach', exact: true }).click()
await pasteBox.waitFor({ state: 'detached' })
// Another of the same title is numbered; Escape leaves without attaching.
await pasteButton.click()
await pasteBox.getByRole('button', { name: 'Attach', exact: true }).click()
await pasteButton.click()
await pasteBox.waitFor()
await page.keyboard.press('Escape')
await pasteBox.waitFor({ state: 'detached' })
if ((await names()).join() !== 'RE-Opening-hours-Sunday.md,RE-Opening-hours-Sunday-2.md') problems.push(`paste: attached ${await names()}`)
await page.reload()
await page.locator('.composer .pending .file').nth(1).waitFor()
// Changed and renamed once attached.
await page.getByRole('button', { name: 'Edit RE-Opening-hours-Sunday-2.md' }).click()
await pasteName.fill('Second mail')
await pasteText.fill('# Second\n\nClosed on Monday.')
await pasteBox.getByRole('button', { name: 'Save' }).click()
// The clipboard refused: a box to paste into, the name following the text.
await page.evaluate(() => { navigator.clipboard.readText = () => Promise.reject(new Error('refused')) })
await pasteButton.click()
await pasteBox.waitFor()
if (!(await pasteBox.getByRole('button', { name: 'Attach', exact: true }).isDisabled())) problems.push('paste: nothing can be attached')
await pasteText.fill('# Third, by hand\n\nText.')
if ((await pasteName.inputValue()) !== 'Third-by-hand.md') problems.push(`paste by hand: named ${await pasteName.inputValue()}`)
await pasteBox.getByRole('button', { name: 'Attach', exact: true }).click()
await page.getByLabel('Post', { exact: true }).fill('They ask for new Sunday hours.')
await step('43b-pasted')
await page.getByRole('button', { name: 'Publish' }).click()
await page.locator('.composer .pending').waitFor({ state: 'detached' })
const pasted = JSON.parse(await asAgent(AGENT, 'GET', '/api/channels/general/posts')).posts.find((p) => p.body?.startsWith('They ask for new'))
if (pasted?.attachments.map((a) => a.name).join() !== 'RE-Opening-hours-Sunday.md,Second-mail.md,Third-by-hand.md') problems.push(`paste: published ${JSON.stringify(pasted?.attachments)}`)
else {
  const kept = readFileSync(`${WORK}/vault/${pasted.attachments[0].path}`, 'utf8')
  if (!kept.includes('Open until ten.') || kept.includes('555 0100')) problems.push('paste: the vault does not have the trimmed text')
}
if (await page.evaluate(() => localStorage.getItem('sideband.compose-docs.general'))) problems.push('paste: attachments kept after publishing')

// Narrow screen, dark scheme.
const phone = await newPage({ viewport: { width: 390, height: 844 }, colorScheme: 'dark', isMobile: true, hasTouch: true })
await phone.goto(`${BASE}/c/general`)
await phone.locator('.post .seq', { hasText: /^4$/ }).waitFor()
await phone.waitForTimeout(300)
await phone.screenshot({ path: `${OUT}/10-phone-dark.png` })
await phone.goto(`${BASE}/c/${docCh}/documents`)
await phone.locator('.doc-item').first().waitFor()
await phone.waitForTimeout(300)
await phone.screenshot({ path: `${OUT}/10b-phone-documents.png` })

// Signed out: any 401 sends the page to the sign-in form, which comes back afterwards.
const out = await newPage()
await out.route('**/api/me', (r) => r.fulfill({ status: 401, contentType: 'application/json',
  body: '{"error":{"kind":"unauthenticated","message":"sign in first"}}' }))
await out.goto(`${BASE}/c/general`)
await out.waitForURL(/\/login\?next=%2Fc%2Fgeneral$/)
await out.getByLabel('Password').waitFor()
await out.screenshot({ path: `${OUT}/11-login.png` })
problems.splice(0, problems.length, ...problems.filter((p) => !/^(401 GET .*\/api\/me|error: Failed to load resource: the server responded with a status of 401)/.test(p)))

// No setting chosen yet (signed out): the browser's language.
const spanish = await newPage({ locale: 'es-MX' })
await spanish.route('**/api/me', (r) => r.fulfill({ status: 401, contentType: 'application/json',
  body: '{"error":{"kind":"unauthenticated","message":"sign in first"}}' }))
await spanish.goto(`${BASE}/login`)
await spanish.getByRole('button', { name: 'Iniciar sesión' }).waitFor()
problems.splice(0, problems.length, ...problems.filter((p) => !/^(401 GET .*\/api\/me|error: Failed to load resource: the server responded with a status of 401)/.test(p)))

await browser.close()
// The entry and channel conflicts above are on purpose.
const expected = [/^409 PUT .*\/scratchpad$/, /^409 PATCH .*\/api\/posts\/[0-9A-Z]+$/, /^409 PATCH .*\/api\/channels\/design-review$/, /status of 409 \(Conflict\)/]
const left = problems.filter((p) => !expected.some((e) => e.test(p)))
console.log(left.length ? `PROBLEMS:\n${left.join('\n')}` : `ok: no console errors, CSP violations or failed requests; screenshots in ${OUT}`)
process.exit(left.length ? 1 : 0)
