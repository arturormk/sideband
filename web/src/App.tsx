import { useCallback, useEffect, useRef, useState } from 'react'
import { api, ApiError, whenSignedOut, type Me } from './api'
import { go, useRoute } from './route'
import { SignIn, ChooseHandle } from './Gate'
import { Workspace } from './Workspace'
import { onOpen, renew } from './push'
import { applySettings, cachedSettings, t, type Settings } from './i18n'

export default function App() {
  const route = useRoute()
  const [me, setMe] = useState<Me | null | 'signed-out'>(null)
  const [problem, setProblem] = useState<string | null>(null)
  // The profile's settings once known; until then this device's last ones (main.tsx applied them).
  const [settings, setSettings] = useState<Settings>(cachedSettings)
  // Changes show at once and are saved one after another; an answer about an earlier state (an
  // older save's, or a profile read meanwhile) never undoes a newer change.
  const saves = useRef({
    last: Promise.resolve() as Promise<unknown>,
    latest: 0, // the newest change
    waiting: 0, // changes not answered yet
    moved: 0, // goes up when a save starts or ends: a profile read across that may be old
    kept: settings, // as the server last confirmed them
  })

  const load = useCallback(() => {
    setProblem(null)
    const moved = saves.current.moved
    const read_at = performance.now()
    api
      .me()
      .then((m) => {
        if (m.settings && saves.current.waiting === 0 && saves.current.moved === moved) {
          saves.current.kept = m.settings
          applySettings(m.settings)
          setSettings(m.settings)
        }
        setMe({ ...m, read_at })
      })
      .catch((e: ApiError) => {
        if (e.status === 401) setMe('signed-out')
        else setProblem(e.message)
      })
  }, [])

  useEffect(load, [load])
  useEffect(() => whenSignedOut(() => setMe('signed-out')), [])

  // A touched notification leads here (D35), and being here keeps this device's coming.
  useEffect(() => onOpen((path) => go(path)), [])
  useEffect(() => {
    if (me === null || me === 'signed-out') return
    const f = () => {
      if (document.visibilityState === 'visible') renew(me)
    }
    f()
    document.addEventListener('visibilitychange', f)
    return () => document.removeEventListener('visibilitychange', f)
  }, [me])

  // Signed out anywhere: the sign-in page, coming back here afterwards.
  useEffect(() => {
    if (me === 'signed-out' && route.page !== 'login') {
      const here = window.location.pathname + window.location.search
      go(`/login?next=${encodeURIComponent(here)}`, true)
    }
  }, [me, route.page])

  const changeSettings = async (s: Settings) => {
    const q = saves.current
    const show = (x: Settings) => {
      applySettings(x)
      setSettings(x)
    }
    const n = ++q.latest
    q.waiting++
    q.moved++
    show(s)
    const save = q.last.then(() => api.saveSettings(s))
    q.last = save.catch(() => {})
    try {
      q.kept = await save
      if (n === q.latest) show(q.kept)
    } catch (e) {
      if (n === q.latest) show(q.kept)
      throw e
    } finally {
      q.waiting--
      q.moved++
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
  if (route.page === 'login') return <SignIn route={route} me={me} />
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
