import { useCallback, useEffect, useState } from 'react'
import { api, ApiError, whenSignedOut, type Me } from './api'
import { go, useRoute } from './route'
import { SignIn, ChooseHandle } from './Gate'
import { Workspace } from './Workspace'

export default function App() {
  const route = useRoute()
  const [me, setMe] = useState<Me | null | 'signed-out'>(null)
  const [problem, setProblem] = useState<string | null>(null)

  const load = useCallback(() => {
    setProblem(null)
    api
      .me()
      .then(setMe)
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

  if (problem) {
    return (
      <main className="gate">
        <h1 className="wordmark">Sideband</h1>
        <p role="alert">{problem}</p>
        <button onClick={load}>Try again</button>
      </main>
    )
  }
  if (route.page === 'login') return <SignIn next={route.next} failed={route.error} me={me} />
  if (me === null || me === 'signed-out') return <main className="gate" aria-busy="true" />
  if (!me.handle) return <ChooseHandle me={me} onChosen={load} />
  return <Workspace me={{ ...me, handle: me.handle }} route={route} />
}
