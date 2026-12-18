// Every text the client translates must have its Spanish (src/es.json), and es.json should hold
// nothing else. Texts are found as the literal first argument of t(), and both literals of
// plural(). Run by `npm run build`; `--list` prints the missing ones as JSON, to fill in.
import { readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'

const SRC = join(import.meta.dirname, '../src')
const lit = String.raw`'((?:[^'\\]|\\.)*)'`
const patterns = [new RegExp(String.raw`\bt\(\s*${lit}`, 'g'), new RegExp(String.raw`\bplural\([^,]+,\s*${lit},\s*${lit}`, 'g')]
const used = new Set()
for (const f of readdirSync(SRC).filter((f) => /\.tsx?$/.test(f))) {
  const text = readFileSync(join(SRC, f), 'utf8')
  for (const re of patterns) for (const m of text.matchAll(re)) for (const s of m.slice(1)) used.add(s.replace(/\\(.)/g, '$1'))
}
const es = JSON.parse(readFileSync(join(SRC, 'es.json'), 'utf8'))
const missing = [...used].filter((k) => !(k in es)).sort()
const unused = Object.keys(es).filter((k) => !used.has(k)).sort()
if (process.argv.includes('--list')) {
  console.log(JSON.stringify(Object.fromEntries(missing.map((k) => [k, ''])), null, 2))
  process.exit(0)
}
for (const k of unused) console.warn(`es.json: not used: ${JSON.stringify(k)}`)
const empty = Object.entries(es).filter(([, v]) => !v).map(([k]) => k)
for (const k of [...missing, ...empty]) console.error(`no Spanish for ${JSON.stringify(k)}`)
// The same {placeholders} in both languages.
const marks = (s) => [...s.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).sort().join()
const odd = Object.entries(es).filter(([k, v]) => v && marks(k) !== marks(v)).map(([k]) => k)
for (const k of odd) console.error(`es.json: placeholders differ: ${JSON.stringify(k)}`)
if (missing.length || empty.length || odd.length) process.exit(1)
console.log(`i18n: ${used.size} texts, all in Spanish`)
