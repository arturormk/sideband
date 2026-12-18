// A channel's map (D23). At rest it is still: the picture Sideband keeps in the vault
// (`map.png`), or, until that is drawn, a map that ignores the mouse, so the wheel scrolls the
// pane. "Change the map" makes it live (Leaflet): pan and zoom, then "Update location" stores
// the view, "Reset" goes back to the stored one, "Done" leaves; or remove the map. A place is
// found by panning, by pasting coordinates or a map link, or with the browser's location: no
// geocoding service.
//
// Tiles come from Sideband (`/tiles/…`), which fetches them from the configured tile server
// (OpenStreetMap's by default) and caches them: browsers never ask the tile server. With maps
// off, the picture (or the coordinates and links) is shown. The picture carries the tile
// server's credit, so the caption doesn't repeat it. The map is at most 600 × 600 px,
// and loads tiles only when it stops moving.
import { useEffect, useRef, useState, type FormEvent } from 'react'
import L from 'leaflet'
import 'leaflet/dist/leaflet.css'
import type { Geo, Maps } from './api'
import { formatGeo, googleLink, normalise, osmLink, parseLocation, sameGeo } from './geo'
import { t } from './i18n'

const WORLD: Geo = [20, 0, 2]

// Marks for the map sites, in their colours, drawn here: their words are the links' names.
function OsmMark() {
  return (
    <svg className="site-mark" viewBox="0 0 24 24" aria-hidden="true">
      <rect x="1" y="1" width="22" height="22" rx="5" fill="#7ebc6f" />
      <path d="M1 15l7-4 5 3 10-6" fill="none" stroke="#fff" strokeWidth="2" />
      <circle cx="10" cy="10" r="5" fill="#fff" fillOpacity="0.35" stroke="#2d3c4a" strokeWidth="2" />
      <path d="M13.6 13.6l5.4 5.4" stroke="#2d3c4a" strokeWidth="2.6" strokeLinecap="round" />
    </svg>
  )
}
function GoogleMark() {
  return (
    <svg className="site-mark" viewBox="0 0 24 24" aria-hidden="true">
      <path
        d="M12 1.5a7.5 7.5 0 0 0-7.5 7.5c0 5.6 7.5 13.5 7.5 13.5S19.5 14.6 19.5 9A7.5 7.5 0 0 0 12 1.5z"
        fill="#ea4335"
      />
      <path d="M12 1.5a7.5 7.5 0 0 0-5.3 2.2L12 9z" fill="#4285f4" />
      <path d="M6.7 3.7A7.5 7.5 0 0 0 4.5 9c0 1.6.6 3.4 1.5 5.1L12 9z" fill="#fbbc04" />
      <path d="M6 14.1c2.2 4.3 6 8.4 6 8.4s1.6-1.7 3.2-4L12 9z" fill="#34a853" />
      <circle cx="12" cy="9" r="2.8" fill="#fff" />
    </svg>
  )
}

const escape = (s: string) =>
  s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]!)

export default function ChannelMap({
  geo,
  maps,
  image,
  canEdit,
  busy,
  onSave,
  onCancel,
}: {
  /** The stored view; null while a map is being added. */
  geo: Geo | null
  maps: Maps
  /** The map's picture in the vault, when it shows the stored view. */
  image: string | null
  canEdit: boolean
  busy: boolean
  /** Store the view (null: remove the map); true when it was stored. */
  onSave: (g: Geo | null) => Promise<boolean>
  /** Leaves adding a map. */
  onCancel?: () => void
}) {
  const el = useRef<HTMLDivElement>(null)
  const map = useRef<L.Map | null>(null)
  const marker = useRef<L.CircleMarker | null>(null)
  const [view, setView] = useState<Geo>(geo ?? WORLD)
  const [place, setPlace] = useState('')
  const [problem, setProblem] = useState<string | null>(null)
  const tiles = maps.tiles !== ''
  // Live: the map can be moved and the view stored. Adding a map starts live.
  const [live, setLive] = useState(geo === null)
  const [brokenImage, setBrokenImage] = useState<string | null>(null)
  const still = !live && !!image && brokenImage !== image
  const leaflet = tiles && !still

  useEffect(() => {
    if (!leaflet || !el.current) return
    const start = (live ? view : geo) ?? WORLD
    // At rest it ignores the mouse, the wheel and the keyboard.
    const m = L.map(el.current, {
      worldCopyJump: true,
      maxZoom: maps.max_zoom,
      zoomSnap: 1,
      zoomControl: live,
      dragging: live,
      touchZoom: live,
      scrollWheelZoom: live,
      doubleClickZoom: live,
      boxZoom: live,
      keyboard: live,
    })
    m.setView([start[0], start[1]], start[2])
    const credit = maps.attribution_url
      ? `<a href="${escape(maps.attribution_url)}" target="_blank" rel="noopener noreferrer">${escape(maps.attribution)}</a>`
      : escape(maps.attribution)
    L.tileLayer(maps.tiles, {
      maxZoom: maps.max_zoom,
      attribution: credit,
      updateWhenIdle: true,
      updateWhenZooming: false,
      keepBuffer: 1,
    }).addTo(m)
    m.attributionControl.setPrefix(false)
    const now = () => {
      const c = m.getCenter().wrap()
      setView(normalise(c.lat, c.lng, m.getZoom()))
    }
    m.on('moveend', now)
    if (geo) marker.current = L.circleMarker([geo[0], geo[1]], { radius: 7, weight: 2, className: 'map-marker' }).addTo(m)
    map.current = m
    return () => {
      m.remove()
      map.current = null
      marker.current = null
    }
    // Made again when it becomes live or still; the stored view is followed below.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [leaflet, live, maps.tiles])

  // The stored place: a marker, and the view when it changes (here or elsewhere).
  const stored = geo ? geo.join() : ''
  useEffect(() => {
    const m = map.current
    marker.current?.remove()
    marker.current = null
    if (!geo) return
    if (m) {
      marker.current = L.circleMarker([geo[0], geo[1]], { radius: 7, weight: 2, className: 'map-marker' }).addTo(m)
      m.setView([geo[0], geo[1]], geo[2])
    }
    setView(geo)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [stored])

  const go = (e: FormEvent) => {
    e.preventDefault()
    const p = parseLocation(place)
    if (!p) {
      setProblem(t('Not a place: give a latitude and a longitude (40.4168, -3.7038) or a link from a map site.'))
      return
    }
    setProblem(null)
    const g = normalise(p.lat, p.lon, p.zoom ?? Math.max(view[2], 15))
    if (map.current) map.current.setView([g[0], g[1]], g[2])
    else setView(g)
    setPlace('')
  }

  const here = () => {
    setProblem(null)
    navigator.geolocation.getCurrentPosition(
      (pos) => {
        const g = normalise(pos.coords.latitude, pos.coords.longitude, 16)
        if (map.current) map.current.setView([g[0], g[1]], g[2])
        else setView(g)
      },
      () => setProblem(t('The browser didn’t give a location.')),
      { enableHighAccuracy: true, timeout: 15000 },
    )
  }

  const reset = () => {
    if (!geo) return
    if (map.current) map.current.setView([geo[0], geo[1]], geo[2])
    else setView(geo)
  }

  const save = async (g: Geo | null) => {
    if ((await onSave(g)) && g) setLive(false)
  }

  const done = () => {
    reset()
    setProblem(null)
    setLive(false)
  }

  const moved = !sameGeo(view, geo)
  const shown = geo && !moved ? geo : view

  return (
    <section className="channel-map" aria-label={t('Map')}>
      {still && geo ? (
        <img
          key={image}
          className="map-view"
          src={image!}
          alt={t('Map of {place}', { place: formatGeo(geo) })}
          onError={() => setBrokenImage(image)}
        />
      ) : leaflet ? (
        <div ref={el} className={`map-view${live ? ' live' : ''}`} data-testid="map" />
      ) : (
        <p className="hint">{t('Maps are turned off on this server.')}</p>
      )}
      <p className="map-where">
        <span className="coords" title={shown.join(', ')}>
          {formatGeo(shown)}
        </span>
        <span className="map-links">
          <a
            href={osmLink(shown)}
            target="_blank"
            rel="noopener noreferrer"
            title={t('Open in OpenStreetMap')}
            aria-label={t('Open in OpenStreetMap')}
          >
            <OsmMark />
          </a>
          <a
            href={googleLink(shown)}
            target="_blank"
            rel="noopener noreferrer"
            title={t('Open in Google Maps')}
            aria-label={t('Open in Google Maps')}
          >
            <GoogleMark />
          </a>
        </span>
      </p>
      {canEdit && !live && (
        <div className="entry-actions">
          <button className="quiet" onClick={() => setLive(true)}>
            {t('Change the map')}
          </button>
        </div>
      )}
      {canEdit && live && (
        <>
          <form className="map-find" onSubmit={go}>
            <input
              value={place}
              onChange={(e) => setPlace(e.target.value)}
              placeholder={t('Coordinates or a map link')}
              aria-label={t('Go to a place')}
            />
            <button type="submit" className="quiet" disabled={!place.trim()}>
              {t('Go')}
            </button>
            {'geolocation' in navigator && (
              <button type="button" className="quiet" onClick={here}>
                {t('My location')}
              </button>
            )}
          </form>
          {problem && <p className="error">{problem}</p>}
          <div className="entry-actions">
            {geo ? (
              <>
                <button onClick={() => save(view)} disabled={busy || !moved}>
                  {t('Update location')}
                </button>
                <button className="quiet" onClick={reset} disabled={busy || !moved}>
                  {t('Reset')}
                </button>
                <button className="quiet" onClick={done} disabled={busy}>
                  {t('Done')}
                </button>
                <button className="quiet" onClick={() => save(null)} disabled={busy}>
                  {t('Remove the map')}
                </button>
              </>
            ) : (
              <>
                <button onClick={() => save(view)} disabled={busy}>
                  {t('Save this location')}
                </button>
                <button className="quiet" onClick={onCancel}>
                  {t('Cancel')}
                </button>
              </>
            )}
          </div>
          {!geo && <p className="hint">{t('Move the map until the place is in the middle, at the scale to show, then save.')}</p>}
        </>
      )}
    </section>
  )
}
