// Live events (SSE, /api/events). They only say that something happened; the client then
// fetches what it needs. On reconnecting, `ready` carries every channel's last seq, so the
// stream catches up with "since N" (pull always works, C23).
import { useEffect, useRef } from 'react'

export type LiveEvent =
  | { type: 'ready'; last_seq: Record<string, number> }
  | { type: 'post'; channel: string; seq: number; id: string; author: string }
  | { type: 'scratchpad'; channel: string; author: string }
  | { type: 'participant'; handle: string }
  | { type: 'external'; path: string; kind: string; action: string }
  | { type: 'lagged' }

export function useLiveEvents(on: (e: LiveEvent) => void) {
  const handler = useRef(on)
  useEffect(() => {
    handler.current = on
  })
  useEffect(() => {
    const src = new EventSource('/api/events')
    const types = ['ready', 'post', 'scratchpad', 'participant', 'external', 'lagged'] as const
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
      src.addEventListener(t, f)
      return [t, f] as const
    })
    return () => {
      listeners.forEach(([t, f]) => src.removeEventListener(t, f))
      src.close()
    }
  }, [])
}
