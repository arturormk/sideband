// Your own folders and names for channels (D24) as this page shows and saves them. Changes show
// at once and are saved one after another, each against what the server last confirmed.
//
// An answer about an earlier state never undoes a newer change: only the newest change's answer
// is shown, and a profile read before the last save ended is read again instead of used.
import { useCallback, useEffect, useRef, useState } from 'react'
import { api, type ApiError, type ChannelLayout, type Me } from './api'
import { t } from './i18n'
import { EMPTY } from './layout'

export function useLayout(me: Me, onProblem: (message: string) => void, readAgain: () => void) {
  const [layout, setLayout] = useState<ChannelLayout>(me.channel_layout ?? EMPTY)
  const q = useRef({
    last: Promise.resolve(true) as Promise<boolean>,
    kept: me.channel_layout ?? EMPTY, // as the server last confirmed it
    latest: 0, // the newest change
    waiting: 0, // changes not answered yet
    ended: 0, // when the last answer came
    missed: false, // a profile read was too old to use
    refused: 0, // the newest change made when one was refused: those before it go too
  })
  const again = useRef(readAgain)
  useEffect(() => {
    again.current = readAgain
  })

  // Read again: changed in another tab, or in the vault.
  useEffect(() => {
    const s = q.current
    if (s.waiting) {
      s.missed = true
      return
    }
    if ((me.read_at ?? 0) < s.ended) {
      again.current()
      return
    }
    s.kept = me.channel_layout ?? EMPTY
    setLayout(s.kept)
  }, [me])

  const save = useCallback(
    (l: ChannelLayout): Promise<boolean> => {
      const s = q.current
      const n = ++s.latest
      s.waiting++
      setLayout(l)
      const run = async () => {
        // Made over a change that was refused: it would undo what was changed elsewhere.
        if (n <= s.refused) return false
        try {
          s.kept = await api.saveLayout(l, s.kept)
          if (n === s.latest) setLayout(s.kept)
          return true
        } catch (err) {
          const x = err as ApiError
          if (x.kind === 'layout_changed' && x.extra.current) {
            s.kept = x.extra.current as ChannelLayout
            s.refused = s.latest
            setLayout(s.kept)
            onProblem(t('Your folders were changed elsewhere (in another tab, or in the vault): here they are as they are now. Make your change again.'))
          } else {
            // A newer change holds this one too, and is still to be saved.
            if (n === s.latest) setLayout(s.kept)
            onProblem(x.message)
          }
          return false
        }
      }
      const done = s.last.then(run).finally(() => {
        s.waiting--
        s.ended = performance.now()
        if (!s.waiting && s.missed) {
          s.missed = false
          again.current()
        }
      })
      s.last = done
      return done
    },
    [onProblem],
  )
  return [layout, save] as const
}
