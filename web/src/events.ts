// Live events (SSE, /api/events). They only say that something happened; the client then
// fetches what it needs. On reconnecting, `ready` carries every channel's last seq, so the
// stream catches up with "since N" (pull always works, C23).
import { useEffect, useRef } from 'react'
import { api, ApiError } from './api'

export type LiveEvent =
  | { type: 'ready'; last_seq: Record<string, number> }
  | { type: 'post'; channel: string; seq: number; id: string; author: string }
  | { type: 'edited'; channel: string; seq: number; id: string; author: string }
  | { type: 'deleted'; channel: string; seq: number; id: string; author: string; by: string }
  | { type: 'attachment_removed'; channel: string; seq: number; id: string; by: string }
  | { type: 'scratchpad'; channel: string; author: string }
  | { type: 'participant'; handle: string }
  | { type: 'flags'; handle: string }
  | { type: 'app' }
  | { type: 'channel'; name: string }
  | { type: 'moved'; channel: string; to: string; ids: string[] }
  | { type: 'wiki'; channel: string; page: string; action: 'saved' | 'retitled' | 'deleted'; to?: string }
  | { type: 'external'; path: string; kind: string; action: string }
  | { type: 'lagged' }

const FIRST_RETRY_MS = 2_000
const LAST_RETRY_MS = 60_000

export function useLiveEvents(on: (e: LiveEvent) => void) {
  const handler = useRef(on)
  useEffect(() => {
    handler.current = on
  })
  useEffect(() => {
    const types = ['ready', 'post', 'edited', 'deleted', 'attachment_removed', 'scratchpad', 'participant', 'flags', 'app', 'channel', 'moved', 'wiki', 'external', 'lagged'] as const
    const listeners = types.map((t) => {
      const f = (m: MessageEvent) => {
        let data: object = {}
        try {
          data = m.data ? JSON.parse(m.data) : {}
        } catch {
          return
        }
        handler.current({ ...data, type: t } as LiveEvent)
      }
      return [t, f] as const
    })

    let src: EventSource | null = null
    let retry: ReturnType<typeof setTimeout> | undefined
    let delay = FIRST_RETRY_MS
    let stopped = false

    const again = () => {
      if (stopped) return
      retry = setTimeout(open, delay)
      delay = Math.min(delay * 2, LAST_RETRY_MS)
    }

    const open = () => {
      const s = new EventSource('/api/events')
      src = s
      listeners.forEach(([t, f]) => s.addEventListener(t, f))
      s.addEventListener('open', () => {
        delay = FIRST_RETRY_MS
      })
      s.addEventListener('error', () => {
        // After a dropped connection the browser reconnects by itself. It gives up for good
        // (CLOSED) when the answer isn't an event stream: LoginProxy's redirect to the sign-in
        // page once the session has ended, or a 502 while a proxy restarts.
        if (s.readyState !== EventSource.CLOSED) return
        listeners.forEach(([t, f]) => s.removeEventListener(t, f))
        api.me().then(again, (e: ApiError) => {
          // Signed out: request() has told the app, which shows the sign-in page.
          if (e.status !== 401) again()
        })
      })
    }

    open()
    return () => {
      stopped = true
      clearTimeout(retry)
      if (src) {
        const s = src
        listeners.forEach(([t, f]) => s.removeEventListener(t, f))
        s.close()
      }
    }
  }, [])
}
