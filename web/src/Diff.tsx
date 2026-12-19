// A line diff between two texts: what was removed and what was added, long unchanged
// stretches folded. Shared by documents' versions (D22) and wiki pages' (D26).
import { t } from './i18n'

export type Line = { op: ' ' | '-' | '+'; text: string }
export const MAX_LINES = 3000

/** Lines removed from `a` and added in `b`: a longest-common-subsequence diff. */
export function diffLines(a: string[], b: string[]): Line[] {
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

export function DiffLines({ lines }: { lines: Line[] }) {
  return (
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
  )
}
