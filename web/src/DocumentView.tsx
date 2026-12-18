// One document in the side pane (D22): a version's content (the current one first), every
// version with the post that published it, a line diff between two Markdown versions, and
// "Upload new version", which writes a post that carries it.
import { useEffect, useRef, useState } from 'react'
import { api, ApiError, type Doc, type DocVersion } from './api'
import { Html, type Opener } from './Html'
import { t } from './i18n'
import { full, when } from './time'

type Line = { op: ' ' | '-' | '+'; text: string }
const MAX_LINES = 3000

/** Lines removed from `a` and added in `b`: a longest-common-subsequence diff. */
function diffLines(a: string[], b: string[]): Line[] {
  const n = a.length
  const m = b.length
  const w = m + 1
  const L = new Uint32Array((n + 1) * w)
  for (let i = n - 1; i >= 0; i--)
    for (let j = m - 1; j >= 0; j--)
      L[i * w + j] = a[i] === b[j] ? L[(i + 1) * w + j + 1] + 1 : Math.max(L[(i + 1) * w + j], L[i * w + j + 1])
  const out: Line[] = []
  let i = 0
  let j = 0
  while (i < n && j < m) {
    if (a[i] === b[j]) {
      out.push({ op: ' ', text: a[i] })
      i++
      j++
    } else if (L[(i + 1) * w + j] >= L[i * w + j + 1]) out.push({ op: '-', text: a[i++] })
    else out.push({ op: '+', text: b[j++] })
  }
  while (i < n) out.push({ op: '-', text: a[i++] })
  while (j < m) out.push({ op: '+', text: b[j++] })
  return out
}

/** Long unchanged stretches folded to a count, keeping 3 lines of context around changes. */
function folded(lines: Line[]): (Line | number)[] {
  const near = lines.map((_, i) => lines.slice(Math.max(0, i - 3), i + 4).some((l) => l.op !== ' '))
  const out: (Line | number)[] = []
  for (let i = 0; i < lines.length; i++) {
    if (near[i]) out.push(lines[i])
    else if (typeof out[out.length - 1] === 'number') out[out.length - 1] = (out[out.length - 1] as number) + 1
    else out.push(1)
  }
  return out
}

async function text(v: DocVersion): Promise<string> {
  const r = await fetch(v.url!, { credentials: 'same-origin', redirect: 'manual' })
  if (!r.ok) throw new Error(t('Version {n} can’t be read.', { n: v.version }))
  return r.text()
}

export function DocumentView({
  path,
  version,
  open,
  openPost,
  canReplace,
  onReplace,
}: {
  path: string
  /** Bumped when posts change: load again. */
  version: number
  open: Opener
  openPost: (id: string) => void
  canReplace: (d: Doc) => boolean
  onReplace: (d: Doc) => void
}) {
  const [doc, setDoc] = useState<Doc | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [shown, setShown] = useState<number | null>(null) // the version shown; null: current
  const [compare, setCompare] = useState<[number, number] | null>(null)
  const seen = useRef<string | null>(null)

  useEffect(() => {
    let gone = false
    api
      .document(path)
      .then((d) => {
        if (gone) return
        // A new version arrived: show it, not an older comparison.
        const key = `${d.id}#${d.count}`
        if (seen.current && seen.current !== key) {
          setShown(null)
          setCompare(null)
        }
        seen.current = key
        setDoc(d)
        setError(null)
      })
      .catch((e: ApiError) => !gone && setError(e.status === 404 ? t('This isn’t in the vault (any more).') : e.message))
    return () => {
      gone = true
    }
  }, [path, version])

  if (error) return <p role="alert" className="error">{error}</p>
  if (!doc) return null
  const versions = doc.versions ?? [doc.current]
  const v = versions.find((x) => x.version === (shown ?? doc.count)) ?? doc.current
  const readable = versions.filter((x) => x.kind === 'markdown' && !x.removed && x.url)

  return (
    <article className="reader document-view">
      <header>
        <h2 className="path">{doc.name}</h2>
        <p className="hint">
          {doc.count > 1
            ? t('{n} versions in {channel}', { n: doc.count, channel: doc.channel })
            : t('One version, in {channel}', { channel: doc.channel })}
        </p>
        <p className="doc-actions">
          {canReplace(doc) && (
            <button onClick={() => onReplace(doc)}>{t('Upload new version')}</button>
          )}
          {readable.length > 1 && !compare && (
            <button
              className="quiet"
              onClick={() => {
                const last = readable[readable.length - 1].version
                setCompare([readable[readable.length - 2].version, last])
              }}
            >
              {t('Compare versions')}
            </button>
          )}
        </p>
      </header>

      {compare ? (
        <Compare versions={readable} pair={compare} onPair={setCompare} onClose={() => setCompare(null)} />
      ) : (
        <section className="doc-content" aria-label={t('Version {n}', { n: v.version })}>
          <p className="hint">
            {v.version === doc.count ? t('Current version ({n})', { n: v.version }) : t('Version {n} of {count}', { n: v.version, count: doc.count })}
            {v.published && (
              <>
                {', '}
                {v.author && `${v.author}, `}
                <time dateTime={v.published} title={full(v.published)}>
                  {when(v.published)}
                </time>
              </>
            )}
            {v.version !== doc.count && (
              <>
                {' '}
                <button className="quiet" onClick={() => setShown(null)}>
                  {t('Show the current one')}
                </button>
              </>
            )}
          </p>
          <Content v={v} open={open} />
        </section>
      )}

      <h3>{t('Versions')}</h3>
      <ol className="doc-versions" reversed>
        {[...versions].reverse().map((x) => (
          <li key={x.path} className={x.version === v.version && !compare ? 'shown' : undefined}>
            <div className="doc-line">
              <button
                className="quiet version-name"
                disabled={x.removed}
                onClick={() => {
                  setCompare(null)
                  setShown(x.version === doc.count ? null : x.version)
                }}
              >
                {t('Version {n}', { n: x.version })}
                {x.name !== doc.name && <span className="hint"> · {x.name}</span>}
              </button>
              {x.removed && <span className="badge">{t('deleted')}</span>}
              <span className="spacer" />
              {x.published && (
                <span className="hint">
                  {x.author && `${x.author}, `}
                  <time dateTime={x.published} title={full(x.published)}>
                    {when(x.published)}
                  </time>
                </span>
              )}
            </div>
            {x.summary && <p className="summary">{x.summary}</p>}
            {x.post && (
              <button className="quiet" onClick={() => openPost(x.post!.id)}>
                {t('Post {seq} in {channel}', { seq: x.post.seq, channel: x.post.channel })}
              </button>
            )}
          </li>
        ))}
      </ol>
    </article>
  )
}

function Content({ v, open }: { v: DocVersion; open: Opener }) {
  const [html, setHtml] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  useEffect(() => {
    setHtml(null)
    setError(null)
    if (v.removed || v.kind !== 'markdown') return
    let gone = false
    api
      .note(v.path)
      .then((n) => !gone && setHtml(n.html))
      .catch((e: ApiError) => !gone && setError(e.message))
    return () => {
      gone = true
    }
  }, [v.path, v.removed, v.kind])
  if (v.removed) return <p className="hint">{t('This version was deleted for good.')}</p>
  if (error) return <p role="alert" className="error">{error}</p>
  if (v.kind === 'markdown') return html !== null ? <Html html={html} open={open} className="document" /> : null
  if (v.kind === 'image') return <img src={v.url} alt={v.name} className="full-image" />
  if (v.kind === 'pdf') return <iframe src={v.url} title={v.name} className="pdf-frame" />
  return (
    <p>
      <a href={`${v.url}?download`} download={v.name}>
        {t('Download')} {v.name}
      </a>
    </p>
  )
}

function Compare({
  versions,
  pair,
  onPair,
  onClose,
}: {
  versions: DocVersion[]
  pair: [number, number]
  onPair: (p: [number, number]) => void
  onClose: () => void
}) {
  const [lines, setLines] = useState<Line[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [a, b] = pair
  useEffect(() => {
    const va = versions.find((x) => x.version === a)
    const vb = versions.find((x) => x.version === b)
    if (!va || !vb) return
    let gone = false
    setLines(null)
    setError(null)
    Promise.all([text(va), text(vb)])
      .then(([ta, tb]) => {
        if (gone) return
        const la = ta.split('\n')
        const lb = tb.split('\n')
        if (la.length > MAX_LINES || lb.length > MAX_LINES) setError(t('These versions are too long to compare here.'))
        else setLines(diffLines(la, lb))
      })
      .catch((e: Error) => !gone && setError(e.message))
    return () => {
      gone = true
    }
  }, [a, b, versions])
  const pick = (value: number, set: (n: number) => void, label: string) => (
    <select value={value} onChange={(e) => set(Number(e.target.value))} aria-label={label}>
      {versions.map((x) => (
        <option key={x.version} value={x.version}>
          {t('Version {n}', { n: x.version })}
        </option>
      ))}
    </select>
  )
  const changed = lines?.some((l) => l.op !== ' ')
  return (
    <section className="doc-compare" aria-label={t('Compare versions')}>
      <p className="doc-line">
        {pick(a, (n) => onPair([n, b]), t('Earlier version'))}
        <span>→</span>
        {pick(b, (n) => onPair([a, n]), t('Later version'))}
        <span className="spacer" />
        <button className="quiet" onClick={onClose}>
          {t('Close the comparison')}
        </button>
      </p>
      {error && <p role="alert" className="error">{error}</p>}
      {lines && !changed && <p className="hint">{t('The two versions are the same.')}</p>}
      {lines && changed && (
        <pre className="diff">
          {folded(lines).map((l, i) =>
            typeof l === 'number' ? (
              <span key={i} className="same">
                {t('… {n} unchanged lines …', { n: l })}
                {'\n'}
              </span>
            ) : (
              <span key={i} className={l.op === '+' ? 'add' : l.op === '-' ? 'del' : undefined}>
                {l.op} {l.text}
                {'\n'}
              </span>
            ),
          )}
        </pre>
      )}
    </section>
  )
}
