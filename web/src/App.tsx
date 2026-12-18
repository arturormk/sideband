import { useCallback, useEffect, useState } from 'react'
import { api, ApiError, whenSignedOut, type Me } from './api'
import { go, useRoute } from './route'
import { SignIn, ChooseHandle } from './Gate'
import { Workspace } from './Workspace'
import { applySettings, cachedSettings, t, type Settings } from './i18n'

export default function App() {
  const route = useRoute()
  const [me, setMe] = useState<Me | null | 'signed-out'>(null)
  const [problem, setProblem] = useState<string | null>(null)
  // The profile's settings once known; until then this device's last ones (main.tsx applied them).
  const [settings, setSettings] = useState<Settings>(cachedSettings)

  const load = useCallback(() => {
    setProblem(null)
    api
      .me()
      .then((m) => {
        if (m.settings) {
          applySettings(m.settings)
          setSettings(m.settings)
        }
        setMe(m)
      })
      .catch((e: ApiError) => {
        if (e.status === 401) setMe('signed-out')
        else setProblem(e.message)
      })
  }, [])

  useEffect(load, [load])
  useEffect(() => whenSignedOut(() => setMe('signed-out')), [])

  // Signed out anywhere: the sign-in page, coming back here afterwards.
  useEffect(() => {
    if (me === 'signed-out' && route.page !== 'login') {
      const here = window.location.pathname + window.location.search
      go(`/login?next=${encodeURIComponent(here)}`, true)
    }
  }, [me, route.page])

  const changeSettings = async (s: Settings) => {
    const before = settings
    applySettings(s)
    setSettings(s)
    try {
      const saved = await api.saveSettings(s)
      applySettings(saved)
      setSettings(saved)
    } catch (e) {
      applySettings(before)
      setSettings(before)
      throw e
    }
  }

  if (problem) {
    return (
      <main className="gate">
        <h1 className="wordmark">Sideband</h1>
        <p role="alert">{problem}</p>
        <button onClick={load}>{t('Try again')}</button>
      </main>
    )
  }
  if (route.page === 'login') return <SignIn next={route.next} failed={route.error} me={me} />
  if (me === null || me === 'signed-out') return <main className="gate" aria-busy="true" />
  if (!me.handle) return <ChooseHandle me={me} onChosen={load} />
  return (
    <Workspace
      me={{ ...me, handle: me.handle }}
      route={route}
      settings={settings}
      onSettings={changeSettings}
      onMeChanged={load}
    />
  )
}
