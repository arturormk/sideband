// The participant's settings for this client (D15): light or dark, and the language. They live
// in the participant's profile in the vault; this device keeps a copy, for the sign-in page and
// for the moment before /api/me answers.
//
// Translation: English text is the key; es.json has its Spanish. `npm run build` fails when a
// text passed to t() has no Spanish (scripts/check-i18n.mjs).
import ES from './es.json'

export type Lang = 'en' | 'es'
export type Theme = 'system' | 'light' | 'dark'
export interface Settings {
  theme: Theme | null
  language: Lang | null
}

const KEY = 'sideband.settings'
const es: Record<string, string> = ES
let lang: Lang = 'en'

/** The browser's language, when the participant hasn't chosen one. */
export function browserLang(): Lang {
  return (navigator.languages?.[0] ?? navigator.language ?? 'en').toLowerCase().startsWith('es') ? 'es' : 'en'
}

export function cachedSettings(): Settings {
  try {
    const s = JSON.parse(localStorage.getItem(KEY) ?? '{}')
    return { theme: s.theme ?? null, language: s.language ?? null }
  } catch {
    return { theme: null, language: null }
  }
}

/** Make the settings current on this page, and remember them on this device. */
export function applySettings(s: Settings) {
  lang = s.language ?? browserLang()
  const root = document.documentElement
  root.lang = lang
  if (s.theme === 'light' || s.theme === 'dark') root.dataset.theme = s.theme
  else delete root.dataset.theme
  try {
    localStorage.setItem(KEY, JSON.stringify(s))
  } catch {
    // private browsing: the settings still apply to this page
  }
}

export const language = () => lang

/** The locale for dates and numbers: the browser's own variant when it is of this language. */
export function locale(): string {
  const b = navigator.language ?? ''
  return b.toLowerCase().startsWith(lang) ? b : lang
}

/** `en` in the current language; `{name}` is replaced by `vars.name`. */
export function t(en: string, vars?: Record<string, string | number>): string {
  const s = lang === 'es' ? (es[en] ?? en) : en
  return vars ? s.replace(/\{(\w+)\}/g, (m, k: string) => (k in vars ? String(vars[k]) : m)) : s
}

/** "1 reply", "3 replies": `one` when n is 1, else `other`, both with {n}. */
export function plural(n: number, one: string, other: string): string {
  return t(n === 1 ? one : other, { n: n.toLocaleString(locale()) })
}

/** "1 word", "250 words": how long a post's text is. */
export function wordCount(n: number): string {
  return plural(n, '{n} word', '{n} words')
}
