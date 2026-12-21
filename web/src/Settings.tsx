// The participant's settings (D15): light or dark, and the language. Saved in their profile in
// the vault, where anyone who reads the vault can see them; applied at once.
import { useRef, useState } from 'react'
import { ApiError } from './api'
import { browserLang, t, type Lang, type Settings, type Theme } from './i18n'

const THEMES: { value: Theme; label: () => string }[] = [
  { value: 'system', label: () => t('Like this device') },
  { value: 'light', label: () => t('Light') },
  { value: 'dark', label: () => t('Dark') },
]
// Each language in its own words, so it can be found whatever is shown now.
const LANGUAGES: { value: Lang; label: string }[] = [
  { value: 'en', label: 'English' },
  { value: 'es', label: 'Español' },
]

export function SettingsForm({
  settings,
  path,
  onChange,
}: {
  settings: Settings
  path: string
  onChange: (s: Settings) => Promise<void>
}) {
  const [error, setError] = useState<string | null>(null)
  const [saved, setSaved] = useState(false)
  const latest = useRef(0) // only the newest change says how it went: it carries the earlier ones
  const change = async (s: Settings) => {
    const n = ++latest.current
    setError(null)
    setSaved(false)
    try {
      await onChange(s)
      if (n === latest.current) setSaved(true)
    } catch (e) {
      if (n === latest.current) setError((e as ApiError).message)
    }
  }
  const theme = settings.theme ?? 'system'
  const lang = settings.language ?? browserLang()
  return (
    <div className="channel-form settings">
      <fieldset>
        <legend>{t('Appearance')}</legend>
        {THEMES.map((o) => (
          <label className="check" key={o.value}>
            <input
              type="radio"
              name="theme"
              value={o.value}
              checked={theme === o.value}
              onChange={() => change({ ...settings, theme: o.value })}
            />
            {o.label()}
          </label>
        ))}
      </fieldset>
      <label>
        {t('Language')}
        <select value={lang} onChange={(e) => change({ ...settings, language: e.target.value as Lang })}>
          {LANGUAGES.map((o) => (
            <option key={o.value} value={o.value} lang={o.value}>
              {o.label}
            </option>
          ))}
        </select>
      </label>
      {error && <p role="alert" className="error">{error}</p>}
      <p className="hint" role="status">
        {saved && `${t('Saved.')} `}
        {t('These settings are kept in your profile, {path}, in the vault: they follow you to any browser, and anyone who reads the vault can see them.', { path })}
      </p>
    </div>
  )
}
