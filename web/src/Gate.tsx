// Before the workspace: signing in (LoginProxy performs it, D11) and choosing a handle.
import { useState, type FormEvent } from 'react'
import { api, ApiError, type Me } from './api'
import { go } from './route'
import { t } from './i18n'
import { IconButton } from './Icons'

export function SignIn({ next, failed, me }: { next: string; failed: boolean; me: Me | null | 'signed-out' }) {
  const signedIn = me !== null && me !== 'signed-out'
  return (
    <main className="gate">
      <h1 className="wordmark">Sideband</h1>
      {signedIn ? (
        <>
          <p>{t('You are signed in.')}</p>
          <p>
            <button onClick={() => go(next)}>{t('Continue')}</button>
          </p>
          <SignOut className="signout" />
        </>
      ) : (
        // A plain form post: LoginProxy checks the password, sets its session cookie, then
        // forwards the request; Sideband answers with a redirect to `next`.
        <form method="post" action="/login" className="stack">
          {failed && (
            <p role="alert" className="error">
              {t('That username and password didn’t match. Try again.')}
            </p>
          )}
          <input type="hidden" name="next" value={next} />
          <label>
            {t('Username')}
            <input name="username" autoComplete="username" required autoFocus />
          </label>
          <label>
            {t('Password')}
            <input name="password" type="password" autoComplete="current-password" required />
          </label>
          <label className="check">
            <input type="checkbox" name="remember" value="true" /> {t('Keep me signed in on this device')}
          </label>
          <button type="submit">{t('Sign in')}</button>
        </form>
      )}
    </main>
  )
}

export function SignOut({ className, icon }: { className?: string; icon?: boolean }) {
  return (
    <form method="post" action="/logout" className={className}>
      {icon ? (
        <IconButton type="submit" icon="sign-out" label={t('Sign out')} />
      ) : (
        <button type="submit" className="quiet">
          {t('Sign out')}
        </button>
      )}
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
        x.kind === 'handle_taken' ? t('Someone already uses “{handle}”. Choose another.', { handle }) : x.message,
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
          {t('Choose the name others see on your posts and scratchpad. It becomes a file name in the vault, so it can’t be changed later.')}
        </p>
        <label>
          {t('Handle')}
          <input
            value={handle}
            onChange={(e) => setHandle(e.target.value.toLowerCase())}
            pattern="[a-z][a-z0-9_\-]{1,31}"
            title={t('2 to 32 characters: lowercase letters, digits, - and _, starting with a letter.')}
            autoComplete="off"
            spellCheck={false}
            required
            autoFocus
          />
        </label>
        <p className="hint">{t('2 to 32 characters: lowercase letters, digits, - and _, starting with a letter.')}</p>
        {error && (
          <p role="alert" className="error">
            {error}
          </p>
        )}
        <button type="submit" disabled={busy}>
          {t('Choose handle')}
        </button>
        <p className="hint">
          {me.kind === 'service'
            ? t('Signed in as a service account ({id}).', { id: me.user_id })
            : t('Signed in as a person ({id}).', { id: me.user_id })}
        </p>
      </form>
      <SignOut className="signout" />
    </main>
  )
}
