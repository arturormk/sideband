// Before the workspace: signing in (LoginProxy performs it, D11), with a code from an
// authenticator app where LoginProxy requires one, and choosing a handle.
import { useEffect, useMemo, useState, type FormEvent, type ReactNode } from 'react'
import { api, ApiError, type Me } from './api'
import { go, type LoginError, type Route } from './route'
import { t } from './i18n'
import { IconButton } from './Icons'

type LoginRoute = Extract<Route, { page: 'login' }>

export function SignIn({ route, me }: { route: LoginRoute; me: Me | null | 'signed-out' }) {
  const signedIn = me !== null && me !== 'signed-out'
  const { next, step, error } = route
  let body
  if (step === 'recovery-codes') body = <RecoveryCodes next={next} />
  else if (signedIn) {
    body = (
      <>
        <p>{t('You are signed in.')}</p>
        <p>
          <button onClick={() => go(next)}>{t('Continue')}</button>
        </p>
        <SignOut className="signout" />
      </>
    )
  } else if (step === 'code') body = <CodeStep next={next} error={error} />
  else if (step === 'enroll') body = <EnrollStep next={next} error={error} />
  else if (step === 'invitation') body = <InvitationStep next={next} invitation={route.invitation} />
  else body = <PasswordStep next={next} error={error} />
  return (
    <main className="gate">
      <h1 className="wordmark">Sideband</h1>
      {body}
    </main>
  )
}

// Every step is a plain form post to /login: LoginProxy checks what it carries, then forwards
// the request without the credentials; Sideband answers with a redirect, to `next` or to the
// next step. `step` tells the server which page a wrong code came from.
function StepForm({ next, step, children }: { next: string; step?: string; children: ReactNode }) {
  return (
    <form method="post" action="/login" className="stack">
      <input type="hidden" name="next" value={next} />
      {step && <input type="hidden" name="step" value={step} />}
      {children}
    </form>
  )
}

function Alert({ children }: { children: ReactNode }) {
  return (
    <p role="alert" className="error">
      {children}
    </p>
  )
}

const startOver = (next: string) => `/login?next=${encodeURIComponent(next)}`

function PasswordStep({ next, error }: { next: string; error: LoginError | null }) {
  return (
    <StepForm next={next}>
      {error === 'expired' && <Alert>{t('That took too long. Sign in again.')}</Alert>}
      {error === 'closed' && (
        <Alert>{t('Your account needs an authenticator app, and the time to set one up has passed. Ask an administrator to reopen it.')}</Alert>
      )}
      {error === 'invitation' && (
        <Alert>{t('That setup link isn’t valid for this username, or it has expired. Ask an administrator for a new one.')}</Alert>
      )}
      {(error === '1' || error === 'code') && <Alert>{t('That username and password didn’t match. Try again.')}</Alert>}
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
    </StepForm>
  )
}

function CodeInput() {
  return (
    <label>
      {t('Code')}
      <input
        name="otp"
        inputMode="numeric"
        autoComplete="one-time-code"
        pattern="[0-9]{6}"
        maxLength={6}
        title={t('The 6 digits your authenticator app shows.')}
        required
        autoFocus
      />
    </label>
  )
}

function CodeStep({ next, error }: { next: string; error: LoginError | null }) {
  const [recovery, setRecovery] = useState(false)
  return (
    <StepForm next={next} step="code">
      {error === 'code' && <Alert>{t('That code didn’t work. Try the current one.')}</Alert>}
      {recovery ? (
        <>
          <p>{t('Enter one of the recovery codes you saved when you set up your authenticator app. You will then set up a new one.')}</p>
          <label>
            {t('Recovery code')}
            <input name="recovery_code" autoComplete="off" spellCheck={false} required autoFocus />
          </label>
        </>
      ) : (
        <>
          <p>{t('Enter the code your authenticator app shows for Sideband.')}</p>
          <CodeInput />
        </>
      )}
      <button type="submit">{t('Continue')}</button>
      <p className="hint">
        <button type="button" className="quiet" onClick={() => setRecovery(!recovery)}>
          {recovery ? t('Use the authenticator app instead') : t('Lost your phone? Use a recovery code')}
        </button>{' '}
        <a href={startOver(next)}>{t('Start over')}</a>
      </p>
    </StepForm>
  )
}

/** LoginProxy answers /mfa/setup itself, from the setup in progress; Sideband never sees the secret. */
const SETUP = '/mfa/setup'

async function setupText(format: string): Promise<string> {
  const r = await fetch(`${SETUP}?format=${format}`, { cache: 'no-store' })
  if (!r.ok) throw new Error(String(r.status))
  return (await r.text()).trim()
}

function EnrollStep({ next, error }: { next: string; error: LoginError | null }) {
  const [gone, setGone] = useState(false)
  const [key, setKey] = useState<{ text: string; uri: string } | null>(null)
  const showKey = async () => {
    try {
      const [text, uri] = await Promise.all([setupText('text'), setupText('uri')])
      setKey({ text, uri })
    } catch {
      setGone(true)
    }
  }
  if (gone) {
    return (
      <>
        <Alert>{t('This setup has expired. Sign in again to start a new one.')}</Alert>
        <p>
          <a href={startOver(next)}>{t('Sign in')}</a>
        </p>
      </>
    )
  }
  return (
    <StepForm next={next} step="enroll">
      {error === 'code' && <Alert>{t('That code didn’t work. Check that the app was set up with this QR code, and try the current code.')}</Alert>}
      <p>{t('Sideband needs a code from an authenticator app, such as Google Authenticator, Microsoft Authenticator, Aegis or 1Password, each time you sign in. Scan this QR code with the app:')}</p>
      <img className="qr" src={SETUP} alt={t('QR code for your authenticator app')} onError={() => setGone(true)} />
      {key ? (
        <div className="hint">
          <p>{t('Or enter this key in the app, as a time-based key:')}</p>
          <p>
            <code className="setup-key">{key.text}</code>
          </p>
          <p>
            <a href={key.uri}>{t('Open in the authenticator app on this device')}</a>
          </p>
        </div>
      ) : (
        <p className="hint">
          <button type="button" className="quiet" onClick={showKey}>
            {t('Can’t scan it? Show the key')}
          </button>
        </p>
      )}
      <p>{t('Then enter the code the app shows, to confirm.')}</p>
      <CodeInput />
      <button type="submit">{t('Confirm')}</button>
    </StepForm>
  )
}

// The recovery codes can be read once, within minutes of the setup: one fetch per page, even
// when React runs the effect twice.
let recoveryCodes: Promise<string> | null = null

function RecoveryCodes({ next }: { next: string }) {
  const [codes, setCodes] = useState<string | null>(null)
  const [failed, setFailed] = useState(false)
  const [copied, setCopied] = useState(false)
  const download = useMemo(
    () => (codes ? URL.createObjectURL(new Blob([codes + '\n'], { type: 'text/plain' })) : ''),
    [codes],
  )
  useEffect(() => {
    recoveryCodes ??= setupText('recovery-codes')
    recoveryCodes.then(setCodes, () => setFailed(true))
  }, [])
  const copy = async () => {
    if (!codes) return
    try {
      await navigator.clipboard.writeText(codes)
      setCopied(true)
    } catch {
      // no clipboard: the codes are on the screen
    }
  }
  return (
    <div className="stack">
      <p>{t('Your authenticator app is set up.')}</p>
      {failed && (
        <Alert>{t('The recovery codes can be shown only once, just after the setup, and they are no longer available. If you didn’t save them, ask an administrator to reset your authenticator.')}</Alert>
      )}
      {codes && (
        <>
          <p>{t('Save these recovery codes somewhere safe, apart from your phone. Each one works once, if you lose the app. They won’t be shown again.')}</p>
          <pre className="recovery-codes">{codes}</pre>
          <p>
            <button type="button" className="quiet" onClick={copy}>
              {copied ? t('Copied') : t('Copy')}
            </button>{' '}
            <a href={download} download="sideband-recovery-codes.txt">
              {t('Download')}
            </a>
          </p>
        </>
      )}
      <p>
        <button onClick={() => go(next)} disabled={!codes && !failed}>
          {codes ? t('I saved them. Continue') : t('Continue')}
        </button>
      </p>
    </div>
  )
}

function InvitationStep({ next, invitation }: { next: string; invitation: string }) {
  if (!invitation) {
    // Back from a failed attempt: the token was in the link's fragment, and is not here.
    return (
      <>
        <Alert>{t('That setup link isn’t valid for this username, or it has expired. Ask an administrator for a new one.')}</Alert>
        <p>
          <a href={startOver(next)}>{t('Sign in')}</a>
        </p>
      </>
    )
  }
  return (
    <StepForm next={next} step="invitation">
      <input type="hidden" name="invitation" value={invitation} />
      <p>{t('An administrator sent you this link to set up an authenticator app. Enter your username to start.')}</p>
      <label>
        {t('Username')}
        <input name="username" autoComplete="username" required autoFocus />
      </label>
      <button type="submit">{t('Continue')}</button>
    </StepForm>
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
