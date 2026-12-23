// Notifications of new posts on this device (D35), in the settings: on or off here, for every
// post or only what is addressed to you, and the channels to leave out on all your devices.
import { useEffect, useState } from 'react'
import { api, type ApiError } from './api'
import { t } from './i18n'
import { scopeHere, support, turnOff, turnOn, type Scope } from './push'

export function Notifications({ user, channels }: { user: string; channels: { name: string; label: string }[] }) {
  const [server, setServer] = useState<{ key: string | null; muted: string[] } | null>(null)
  const [scope, setScope] = useState<Scope | null>(() => scopeHere(user))
  const [can, setCan] = useState(support)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  useEffect(() => {
    let gone = false
    api
      .push()
      .then((r) => !gone && setServer(r))
      .catch((e: ApiError) => !gone && setError(e.message))
    return () => {
      gone = true
    }
  }, [])

  const run = async (f: () => Promise<void>) => {
    setBusy(true)
    setError(null)
    try {
      await f()
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setScope(scopeHere(user))
      setCan(support())
      setBusy(false)
    }
  }
  const choose = (s: Scope | null) =>
    run(async () => {
      if (!s) await turnOff()
      else if (server?.key) await turnOn(user, server.key, s)
    })
  const mute = (channel: string, muted: boolean) =>
    run(async () => {
      const r = await api.mutePush(channel, muted)
      setServer((v) => v && { ...v, muted: r.muted })
    })

  const options: { value: Scope | null; label: string }[] = [
    { value: null, label: t('None') },
    { value: 'all', label: t('Every new post') },
    { value: 'mine', label: t('Only mentions of you and posts about yours') },
  ]
  return (
    <fieldset className="notifications" disabled={busy}>
      <legend>{t('Notifications on this device')}</legend>
      {server && !server.key ? (
        <p className="hint">{t('This Sideband sends no notifications.')}</p>
      ) : can === 'install' ? (
        <p className="hint">
          {t('On an iPhone or iPad, first add Sideband to the Home Screen (Share, then “Add to Home Screen”), open it from there, and turn them on here.')}
        </p>
      ) : can === 'no' ? (
        <p className="hint">{t('This browser can’t show notifications from Sideband.')}</p>
      ) : can === 'blocked' ? (
        <p className="hint">{t('Notifications from Sideband are blocked. Allow them in the settings of this browser or device, then come back here.')}</p>
      ) : (
        server && (
          <>
            {options.map((o) => (
              <label className="check" key={o.value ?? 'none'}>
                <input type="radio" name="push" checked={scope === o.value} onChange={() => choose(o.value)} />
                {o.label}
              </label>
            ))}
            <p className="hint">
              {t('A notification shows who posted, the channel and the summary, on the lock screen too if this device allows it. Signing out here ends them.')}
            </p>
          </>
        )
      )}
      {server?.key && scope && (
        <details>
          <summary>{t('Channels that don’t notify you ({n})', { n: server.muted.length })}</summary>
          <p className="hint">{t('On any of your devices.')}</p>
          {channels.map((c) => (
            <label className="check" key={c.name}>
              <input type="checkbox" checked={server.muted.includes(c.name)} onChange={(e) => mute(c.name, e.target.checked)} />
              {c.label}
            </label>
          ))}
        </details>
      )}
      {error && <p role="alert" className="error">{error}</p>}
    </fieldset>
  )
}
