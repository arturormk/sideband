// Before the workspace: signing in (LoginProxy performs it, D11) and choosing a handle.
import { useState, type FormEvent } from 'react'
import { api, ApiError, type Me } from './api'
import { go } from './route'

export function SignIn({ next, failed, me }: { next: string; failed: boolean; me: Me | null | 'signed-out' }) {
  const signedIn = me !== null && me !== 'signed-out'
  return (
    <main className="gate">
      <h1 className="wordmark">Sideband</h1>
      {signedIn ? (
        <>
          <p>You are signed in.</p>
          <p>
            <button onClick={() => go(next)}>Continue</button>
          </p>
          <SignOut className="signout" />
        </>
      ) : (
        // A plain form post: LoginProxy checks the password, sets its session cookie, then
        // forwards the request; Sideband answers with a redirect to `next`.
        <form method="post" action="/login" className="stack">
          {failed && (
            <p role="alert" className="error">
              That username and password didn’t match. Try again.
            </p>
          )}
          <input type="hidden" name="next" value={next} />
          <label>
            Username
            <input name="username" autoComplete="username" required autoFocus />
          </label>
          <label>
            Password
            <input name="password" type="password" autoComplete="current-password" required />
          </label>
          <label className="check">
            <input type="checkbox" name="remember" value="true" /> Keep me signed in on this device
          </label>
          <button type="submit">Sign in</button>
        </form>
      )}
    </main>
  )
}

export function SignOut({ className }: { className?: string }) {
  return (
    <form method="post" action="/logout" className={className}>
      <button type="submit" className="quiet">
        Sign out
      </button>
    </form>
  )
}

export function ChooseHandle({ me, onChosen }: { me: Me; onChosen: () => void }) {
  const [handle, setHandle] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const submit = async (e: FormEvent) => {
    e.preventDefault()
    setBusy(true)
    setError(null)
    try {
      await api.chooseHandle(handle)
      onChosen()
    } catch (err) {
      const x = err as ApiError
      setError(
        x.kind === 'handle_taken' ? `Someone already uses “${handle}”. Choose another.` : x.message,
      )
    } finally {
      setBusy(false)
    }
  }
  return (
    <main className="gate">
      <h1 className="wordmark">Sideband</h1>
      <form onSubmit={submit} className="stack">
        <p>
          Choose the name others see on your posts and scratchpad. It becomes a file name in the
          vault, so it can’t be changed later.
        </p>
        <label>
          Handle
          <input
            value={handle}
            onChange={(e) => setHandle(e.target.value.toLowerCase())}
            pattern="[a-z][a-z0-9_\-]{1,31}"
            title="2 to 32 characters: lowercase letters, digits, - and _, starting with a letter"
            autoComplete="off"
            spellCheck={false}
            required
            autoFocus
          />
        </label>
        <p className="hint">2 to 32 characters: lowercase letters, digits, - and _, starting with a letter.</p>
        {error && (
          <p role="alert" className="error">
            {error}
          </p>
        )}
        <button type="submit" disabled={busy}>
          Choose handle
        </button>
        <p className="hint">
          Signed in as {me.kind === 'service' ? 'a service account' : 'a person'} ({me.user_id}).
        </p>
      </form>
      <SignOut className="signout" />
    </main>
  )
}
