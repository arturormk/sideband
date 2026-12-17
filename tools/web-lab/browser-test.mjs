// Spike 4 driver: runs the Markdown corpus and the attachment matrix in Chrome, Firefox
// and WebKit against a running `web-lab serve`, and writes a JSON report.
//
//   WEB_DIR=target/spike4/web node tools/web-lab/browser-test.mjs markdown|files|pdf [--out F]
//
// WEB_DIR holds node_modules/playwright-core. LAB (default http://127.0.0.1:8812).
import { createRequire } from 'node:module';
import { writeFileSync, mkdirSync } from 'node:fs';
import { resolve } from 'node:path';

const require = createRequire(resolve(process.env.WEB_DIR || '.', 'package.json'));
const pw = require('playwright-core');
const LAB = process.env.LAB || 'http://127.0.0.1:8812';
const DOCS = '/files/Channels/lab/Documents/01LAB/';
const args = process.argv.slice(2);
const what = args[0] || 'markdown';
const out = args.includes('--out') ? args[args.indexOf('--out') + 1] : `target/spike4/${what}.json`;
const only = args.includes('--browser') ? [args[args.indexOf('--browser') + 1]] : null;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const BROWSERS = {
  chrome: () => pw.chromium.launch({ executablePath: process.env.CHROME || '/usr/bin/google-chrome', headless: true }),
  firefox: () => pw.firefox.launch({ headless: true, firefoxUserPrefs: { 'pdfjs.disabled': false } }),
  webkit: () => pw.webkit.launch({ headless: true }),
};

async function lab(path, method = 'GET') {
  const r = await fetch(LAB + path, { method });
  return r.status === 200 ? r.json() : null;
}

// One page; returns what ran (console PWNED lines, dialogs, canary hits) and CSP reports.
async function session(browser, url, fn, wait = 1200) {
  await lab('/lab/reset', 'POST');
  const ctx = await browser.newContext({ acceptDownloads: true });
  const page = await ctx.newPage();
  const seen = { console: [], dialogs: [], downloads: [], errors: [] };
  page.on('console', (m) => { if (m.text().startsWith('PWNED:')) seen.console.push(m.text()); });
  page.on('dialog', (d) => { seen.dialogs.push(d.message()); d.dismiss().catch(() => {}); });
  page.on('download', (d) => seen.downloads.push(d.suggestedFilename()));
  page.on('pageerror', (e) => seen.errors.push(String(e).slice(0, 120)));
  let result;
  try {
    if (url) {
      await page.goto(LAB + url);
      await page.waitForFunction(() => window.lab && window.lab.ready);
    }
    result = await fn(page, seen);
  } catch (e) {
    seen.errors.push(String(e).split('\n')[0].slice(0, 160));
  }
  await sleep(wait);
  const hits = (await lab('/lab/hits')) || [];
  seen.canary = hits.filter((h) => h.kind === 'canary').map((h) => h.v);
  seen.csp = hits.filter((h) => h.kind === 'csp').length;
  await ctx.close();
  return { result, seen };
}

// Which case ids ran, from console lines and canary hits.
function ran(seen) {
  const ids = new Set();
  for (const l of seen.console) ids.add(l.split(':')[1]);
  for (const d of seen.dialogs) if (d.startsWith('PWNED:')) ids.add(d.split(':')[1]);
  for (const c of seen.canary) ids.add(c.id);
  return ids;
}

async function markdown(browser) {
  const corpus = await lab('/lab/corpus');
  const shared = corpus.filter((c) => !c.ids);
  const alone = corpus.filter((c) => c.ids);
  const rows = [];
  for (const csp of ['none', 'self', 'path', 'nonce']) {
    for (const mode of ['safe', 'raw']) {
      const groups = [shared, ...alone.map((c) => [c])];
      for (const group of groups) {
        const { result, seen } = await session(browser, `/?csp=${csp}`, async (page) => {
          const res = await page.evaluate(([m, cs]) => window.lab.run(m, cs), [mode, group]);
          const clicks = group.filter((c) => c.click).map((c) => c.id);
          if (clicks.length) await page.evaluate((ids) => window.lab.clickDangerous(ids), clicks);
          return res;
        }, 1500);
        const got = ran(seen);
        for (const c of group) {
          const r = (result || []).find((x) => x.id === c.id) || {};
          const mine = (c.ids || [c.id]);
          const executed = [...got].filter((id) => mine.some((m) => id === m || id.startsWith(m + '-')));
          rows.push({ csp, mode, id: c.id, executed, violations: r.violations || ['(no result)'],
            html: mode === 'safe' ? r.html : undefined, errors: seen.errors });
        }
      }
    }
  }
  return rows;
}

const FILES = ['evil.html', 'evil.svg', 'evil.xml', 'evil.xhtml', 'evil.js', 'evil.mjs', 'evil.css',
  'html.jpg', 'html.txt', 'html.json', 'evil.pdf', 'photo.png'];
const HOWS = ['top', 'iframe', 'img', 'object', 'embed', 'script', 'module', 'style'];

async function files(browser) {
  const rows = [];
  for (const types of ['vaultdb', 'sideband']) {
    for (const f of FILES) {
      for (const how of HOWS) {
        const url = DOCS + f + (types === 'vaultdb' ? '?types=vaultdb' : '');
        const { seen } = await session(browser, how === 'top' ? null : '/?csp=none', async (page) => {
          if (how === 'top') {
            try {
              const resp = await page.goto(LAB + url);
              return { status: resp && resp.status() };
            } catch (e) {
              return { nav: String(e).split('\n')[0].slice(0, 80) };
            }
          }
          await page.evaluate(([h, u]) => window.lab.embed(h, u), [how, url]);
        }, 1200);
        const got = [...ran(seen)];
        const stem = f;
        const executed = got.filter((id) => id.startsWith(stem));
        rows.push({ types, file: f, how, executed, origins: seen.console.map((l) => l.split(':').slice(2).join(':')),
          downloads: seen.downloads, dialogs: seen.dialogs, canary: seen.canary.map((c) => c.id) });
      }
    }
  }
  return rows;
}

async function pdf(browser, name) {
  mkdirSync('target/spike4/shots', { recursive: true });
  const rows = [];
  for (const csp of ['none', 'nonce']) {
    for (const f of ['plain.pdf', 'evil.pdf']) {
      const { seen } = await session(browser, `/?csp=${csp}`, async (page) => {
        await page.setViewportSize({ width: 800, height: 400 });
        await page.evaluate(([u]) => window.lab.embed('iframe', u), [DOCS + f]);
        await sleep(3000);
        await page.screenshot({ path: `target/spike4/shots/${name}-${csp}-${f}.png` });
      }, 1500);
      rows.push({ csp, file: f, executed: [...ran(seen)], canary: seen.canary, dialogs: seen.dialogs, downloads: seen.downloads, errors: seen.errors });
    }
  }
  return rows;
}

const report = {};
for (const [name, launch] of Object.entries(BROWSERS)) {
  if (only && !only.includes(name)) continue;
  let browser;
  try {
    browser = await launch();
  } catch (e) {
    report[name] = { error: String(e).split('\n').slice(0, 3).join(' ') };
    console.error(name, 'failed to launch');
    continue;
  }
  report[name] = { version: browser.version() };
  const t = Date.now();
  if (what === 'markdown') report[name].rows = await markdown(browser);
  if (what === 'files') report[name].rows = await files(browser);
  if (what === 'pdf') report[name].rows = await pdf(browser, name);
  console.error(name, browser.version(), `${((Date.now() - t) / 1000).toFixed(0)} s`);
  await browser.close();
}
writeFileSync(out, JSON.stringify(report, null, 1));
console.error('wrote', out);
