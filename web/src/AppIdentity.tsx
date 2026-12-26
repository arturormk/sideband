// This Sideband's name and icon as an installed app (D39), in an administrator's settings: what
// tells several Sidebands apart. Both are kept in the vault, for everyone.
import { useEffect, useRef, useState, type FormEvent } from 'react'
import { api, type ApiError, type AppInfo } from './api'
import { t } from './i18n'

const SIDE = 512
const STANDARD_ICON = '/assets/icon-192.png'

interface Picked {
  png: Blob
  url: string
  width: number
  height: number
}

/** Any image the browser can show, as a 512 × 512 PNG: whole, centred, on a transparent ground. */
async function toIcon(file: File): Promise<Picked> {
  const src = URL.createObjectURL(file)
  try {
    const img = new Image()
    img.src = src
    await img.decode()
    // An SVG may have no size of its own.
    const width = img.naturalWidth || SIDE
    const height = img.naturalHeight || SIDE
    const scale = SIDE / Math.max(width, height)
    const canvas = document.createElement('canvas')
    canvas.width = canvas.height = SIDE
    const g = canvas.getContext('2d')!
    g.imageSmoothingQuality = 'high'
    g.drawImage(img, (SIDE - width * scale) / 2, (SIDE - height * scale) / 2, width * scale, height * scale)
    const png = await new Promise<Blob>((ok, fail) => canvas.toBlob((b) => (b ? ok(b) : fail(new Error())), 'image/png'))
    return { png, url: URL.createObjectURL(png), width, height }
  } finally {
    URL.revokeObjectURL(src)
  }
}

export function AppIdentity({ app, onChange }: { app: AppInfo; onChange: (a: AppInfo) => void }) {
  const [name, setName] = useState<string | null>(null) // null: not edited
  const [picked, setPicked] = useState<Picked | 'standard' | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [saved, setSaved] = useState(false)
  const [busy, setBusy] = useState(false)
  const input = useRef<HTMLInputElement>(null)
  const url = picked && picked !== 'standard' ? picked.url : null
  useEffect(() => () => void (url && URL.revokeObjectURL(url)), [url])

  const pick = async (f: File) => {
    setError(null)
    setSaved(false)
    try {
      setPicked(await toIcon(f))
    } catch {
      setError(t('{name} can’t be read as an image.', { name: f.name }))
    }
  }
  const save = async (e: FormEvent) => {
    e.preventDefault()
    setBusy(true)
    setError(null)
    try {
      // One at a time: what was saved stays saved if the other fails.
      if (name !== null) {
        onChange(await api.setAppName(name.trim()))
        setName(null)
      }
      if (picked) {
        onChange(picked === 'standard' ? await api.removeAppIcon() : await api.setAppIcon(picked.png))
        setPicked(null)
      }
      setSaved(true)
    } catch (err) {
      setError((err as ApiError).message)
    } finally {
      setBusy(false)
    }
  }

  const shown = url ?? (picked === 'standard' ? STANDARD_ICON : (app.icon ?? STANDARD_ICON))
  const image = picked && picked !== 'standard' ? picked : null
  return (
    <form className="channel-form settings app-identity" onSubmit={save}>
      <fieldset disabled={busy}>
        <legend>{t('This Sideband as an app')}</legend>
        <p className="hint">
          {t('For everyone, so that several Sidebands can be told apart: the name and icon of the installed app. Browser tabs show the name too, with Sideband’s usual icon.')}
        </p>
        <label>
          {t('Name')}
          <input
            type="text"
            maxLength={45}
            placeholder="Sideband"
            value={name ?? (app.default_name ? '' : app.name)}
            onChange={(e) => {
              setName(e.target.value)
              setSaved(false)
            }}
          />
        </label>
        <div className="app-icon">
          <img src={shown} alt={t('The app’s icon')} width={96} height={96} />
          <div>
            <button type="button" className="quiet" onClick={() => input.current?.click()}>
              {t('Choose an image')}
            </button>
            {(image || (app.icon && picked !== 'standard')) && (
              <button
                type="button"
                className="quiet"
                onClick={() => {
                  setPicked(app.icon ? 'standard' : null)
                  setSaved(false)
                }}
              >
                {t('Use Sideband’s icon')}
              </button>
            )}
            <input
              ref={input}
              type="file"
              accept="image/png,image/jpeg,image/webp,image/svg+xml"
              aria-label={t('Image for the icon')}
              hidden
              onChange={(e) => {
                const f = e.target.files?.[0]
                e.target.value = ''
                if (f) pick(f)
              }}
            />
          </div>
        </div>
        <p className="hint">
          {t('Best: a square image of 512 × 512 pixels or more (PNG, JPEG, WebP or SVG). It is saved as a 512 × 512 PNG.')}
        </p>
        {image && image.width !== image.height && (
          <p className="hint" role="status">
            {t('This image is {w} × {h}, not square: it gets transparent margins.', { w: image.width, h: image.height })}
          </p>
        )}
        {image && Math.max(image.width, image.height) < SIDE && (
          <p className="hint" role="status">
            {t('This image is only {w} × {h}: it may look blurred.', { w: image.width, h: image.height })}
          </p>
        )}
        <div className="entry-actions">
          <button type="submit" disabled={name === null && !picked}>
            {t('Save')}
          </button>
        </div>
        {error && <p role="alert" className="error">{error}</p>}
        {saved && (
          <p className="hint" role="status">
            {t('Saved.')}{' '}
            {t('Reload this page before installing the app. Where it is already installed, the browser may take a day to notice, and may ask first; installing it again is quicker.')}
          </p>
        )}
        <p className="hint">
          {t('Kept in the vault, in the folder {path}. Anyone who can open the sign-in page can see the name and icon.', { path: 'Sideband/' })}
        </p>
      </fieldset>
    </form>
  )
}
