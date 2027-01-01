// An image over the whole window, to look at closely: the wheel, a pinch, a double click, the
// buttons or + and - zoom; dragging or the arrow keys move it. Escape, the button, a click
// beside the image or, on a phone, Back close it. One viewer, in the workspace, serves every
// image shown (`showImage`).
import { useCallback, useEffect, useRef, useState, type KeyboardEvent, type PointerEvent } from 'react'
import { IconButton } from './Icons'
import { t } from './i18n'
import { useOverlay } from './mobile'

interface Shown {
  src: string
  alt: string
}

let host: ((image: Shown) => void) | null = null

export function showImage(src: string, alt: string) {
  host?.({ src, alt })
}

/** The image itself, for one the server makes smaller to show in a text (`?size=1024`). */
function original(src: string): string {
  return src.replace(/\?size=\d+$/, '')
}

/** An image that opens in the viewer. */
export function ZoomableImage({ src, alt }: Shown) {
  return (
    <button className="image-button" title={t('View in the whole window')} onClick={() => showImage(src, alt)}>
      <img src={src} alt={alt} className="full-image" />
    </button>
  )
}

export function ImageViewer() {
  const [image, setImage] = useState<Shown | null>(null)
  const { open, show, hide } = useOverlay('image')
  useEffect(() => {
    host = (i) => {
      setImage(i)
      show()
    }
    return () => {
      host = null
    }
  }, [show])
  return open && image ? <Viewer key={image.src} {...image} onClose={hide} /> : null
}

/** `scale` is relative to the image fitted in the window; `x`, `y` move it from the centre. */
interface View {
  scale: number
  x: number
  y: number
}
const FIT: View = { scale: 1, x: 0, y: 0 }
const STEP = 1.5
const PAN = 80

function Viewer({ src, alt, onClose }: Shown & { onClose: () => void }) {
  const box = useRef<HTMLDialogElement>(null)
  const stage = useRef<HTMLDivElement>(null)
  const img = useRef<HTMLImageElement>(null)
  const [view, setView] = useState(FIT)
  const [dragging, setDragging] = useState(false)
  // What is already on the page is shown until the original is here (or for good, if it can't be).
  const [best, setBest] = useState(src)
  const pointers = useRef(new Map<number, { x: number; y: number }>())
  const press = useRef({ beside: false, moved: 0 })

  useEffect(() => {
    const before = document.activeElement
    const d = box.current
    if (d && !d.open) d.showModal()
    return () => {
      if (before instanceof HTMLElement) before.focus({ preventScroll: true })
    }
  }, [])

  useEffect(() => {
    const full = original(src)
    if (full === src) return
    const loader = new Image()
    loader.onload = () => setBest(full)
    loader.src = full
    return () => {
      loader.onload = null
    }
  }, [src])

  /** How many times its fitted size the image is at one image pixel per CSS pixel. */
  const actual = () => {
    const i = img.current
    return i && i.offsetWidth ? i.naturalWidth / i.offsetWidth : 1
  }

  /** Zoom by `factor` keeping the point (cx, cy) of the window in place, then move by (dx, dy). */
  const change = useCallback((factor: number, cx?: number, cy?: number, dx = 0, dy = 0) => {
    setView((v) => {
      const s = stage.current
      const i = img.current
      if (!s || !i) return v
      const r = s.getBoundingClientRect()
      const px = cx === undefined ? 0 : cx - r.left - r.width / 2
      const py = cy === undefined ? 0 : cy - r.top - r.height / 2
      const scale = Math.min(Math.max(v.scale * factor, 1), Math.max(8, actual() * 2))
      const k = scale / v.scale
      // No further than the image's edge at the window's edge; centred while it fits.
      const within = (n: number, size: number, room: number) => {
        const most = Math.max(0, (size * scale - room) / 2)
        return Math.min(Math.max(n, -most), most)
      }
      return {
        scale,
        x: within(px + dx - (px - v.x) * k, i.offsetWidth, r.width),
        y: within(py + dy - (py - v.y) * k, i.offsetHeight, r.height),
      }
    })
  }, [])

  useEffect(() => {
    const s = stage.current
    if (!s) return
    // Not React's onWheel, which is passive: the page must not zoom or scroll as well.
    const wheel = (e: WheelEvent) => {
      e.preventDefault()
      const lines = e.deltaMode === WheelEvent.DOM_DELTA_PIXEL ? 1 : 30
      // A pinch on a trackpad arrives as a wheel with Ctrl, in small steps.
      change(Math.exp(-e.deltaY * lines * (e.ctrlKey ? 0.01 : 0.002)), e.clientX, e.clientY)
    }
    const resize = () => change(1)
    s.addEventListener('wheel', wheel, { passive: false })
    window.addEventListener('resize', resize)
    return () => {
      s.removeEventListener('wheel', wheel)
      window.removeEventListener('resize', resize)
    }
  }, [change])

  const down = (e: PointerEvent<HTMLDivElement>) => {
    if (e.button !== 0) return
    if (pointers.current.size === 0) press.current = { beside: e.target !== img.current, moved: 0 }
    pointers.current.set(e.pointerId, { x: e.clientX, y: e.clientY })
    e.currentTarget.setPointerCapture(e.pointerId)
    setDragging(true)
  }
  const move = (e: PointerEvent<HTMLDivElement>) => {
    const was = pointers.current.get(e.pointerId)
    if (!was) return
    const now = { x: e.clientX, y: e.clientY }
    const dx = now.x - was.x
    const dy = now.y - was.y
    press.current.moved += Math.hypot(dx, dy)
    const other = [...pointers.current].find(([id]) => id !== e.pointerId)?.[1]
    pointers.current.set(e.pointerId, now)
    if (!other) return change(1, undefined, undefined, dx, dy)
    const before = Math.hypot(was.x - other.x, was.y - other.y)
    const after = Math.hypot(now.x - other.x, now.y - other.y)
    // Around the point between the fingers, which moves half as far as this one did.
    change(before > 0 ? after / before : 1, (was.x + other.x) / 2, (was.y + other.y) / 2, dx / 2, dy / 2)
  }
  const up = (e: PointerEvent<HTMLDivElement>) => {
    pointers.current.delete(e.pointerId)
    if (pointers.current.size === 0) setDragging(false)
  }

  const key = (e: KeyboardEvent) => {
    if (e.ctrlKey || e.metaKey || e.altKey) return
    if (e.key === '+' || e.key === '=') change(STEP)
    else if (e.key === '-') change(1 / STEP)
    else if (e.key === '0') setView(FIT)
    else if (e.key === 'ArrowLeft') change(1, undefined, undefined, PAN, 0)
    else if (e.key === 'ArrowRight') change(1, undefined, undefined, -PAN, 0)
    else if (e.key === 'ArrowUp') change(1, undefined, undefined, 0, PAN)
    else if (e.key === 'ArrowDown') change(1, undefined, undefined, 0, -PAN)
    else return
    e.preventDefault()
  }

  const zoomed = view.scale > 1
  return (
    <dialog
      ref={box}
      className="image-viewer"
      aria-label={alt || t('Image')}
      onKeyDown={key}
      onCancel={(e) => {
        e.preventDefault()
        onClose()
      }}
    >
      <div
        ref={stage}
        className={`image-stage${zoomed ? ' zoomed' : ''}${dragging ? ' dragging' : ''}`}
        onPointerDown={down}
        onPointerMove={move}
        onPointerUp={up}
        onPointerCancel={up}
        onClick={() => press.current.beside && press.current.moved < 5 && onClose()}
        onDoubleClick={(e) => (zoomed ? setView(FIT) : change(Math.max(2, actual()), e.clientX, e.clientY))}
      >
        <img
          ref={img}
          src={best}
          alt={alt}
          draggable={false}
          onLoad={() => change(1)}
          style={{ transform: `translate(${view.x}px, ${view.y}px) scale(${view.scale})` }}
        />
      </div>
      <div className="image-tools">
        <IconButton icon="minus" label={t('Zoom out')} aria-disabled={!zoomed} onClick={() => change(1 / STEP)} />
        <IconButton icon="plus" label={t('Zoom in')} onClick={() => change(STEP)} />
        <IconButton icon="collapse" label={t('Fit in the window')} aria-disabled={!zoomed} onClick={() => setView(FIT)} />
        <IconButton icon="close" label={t('Close')} onClick={() => onClose()} />
      </div>
    </dialog>
  )
}
