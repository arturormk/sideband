// A channel's map (D23): a square, pannable view of `geo` (Leaflet, loaded only when a map is
// shown). Any participant stores the current view with "Update location", goes back to the
// stored one with "Reset", or removes the map. A place is found by panning, by pasting
// coordinates or a map link, or with the browser's location: no geocoding service.
//
// Tiles come from Sideband (`/tiles/…`), which fetches them from the configured tile server
// (OpenStreetMap's by default) and caches them: browsers never ask the tile server. With maps
// off, the coordinates and a link are shown instead. The map is at most 400 × 400 px, and
// loads tiles only when it stops moving, so a view costs a few tiles.
import { useEffect, useRef, useState, type FormEvent } from 'react'
import L from 'leaflet'
import 'leaflet/dist/leaflet.css'
import type { Geo, Maps } from './api'
import { formatGeo, normalise, osmLink, parseLocation, sameGeo } from './geo'
import { t } from './i18n'

const WORLD: Geo = [20, 0, 2]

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
  /** The map's picture in the vault, shown when maps are off. */
  image: string | null
  canEdit: boolean
  busy: boolean
  onSave: (g: Geo | null) => void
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

  useEffect(() => {
    if (!tiles || !el.current) return
    const start = geo ?? WORLD
    const m = L.map(el.current, { worldCopyJump: true, maxZoom: maps.max_zoom, zoomSnap: 1 })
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
    map.current = m
    return () => {
      m.remove()
      map.current = null
      marker.current = null
    }
    // The map is made once; the stored view is followed below.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tiles, maps.tiles])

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
    if (geo && map.current) map.current.setView([geo[0], geo[1]], geo[2])
  }

  const moved = !sameGeo(view, geo)
  const shown = geo && !moved ? geo : view

  return (
    <section className="channel-map" aria-label={t('Map')}>
      {tiles ? (
        <div ref={el} className="map-view" data-testid="map" />
      ) : image && geo ? (
        <img className="map-view" src={image} alt={t('Map of {place}', { place: formatGeo(geo) })} />
      ) : (
        <p className="hint">{t('Maps are turned off on this server.')}</p>
      )}
      <p className="map-where">
        <span className="coords" title={shown.join(', ')}>
          {formatGeo(shown)}
        </span>
        {' · '}
        <a href={osmLink(shown)} target="_blank" rel="noopener noreferrer">
          {t('Open in OpenStreetMap')}
        </a>
      </p>
      {canEdit && (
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
                <button onClick={() => onSave(view)} disabled={busy || !moved}>
                  {t('Update location')}
                </button>
                {tiles && (
                  <button className="quiet" onClick={reset} disabled={busy || !moved}>
                    {t('Reset')}
                  </button>
                )}
                <button className="quiet" onClick={() => onSave(null)} disabled={busy}>
                  {t('Remove the map')}
                </button>
              </>
            ) : (
              <>
                <button onClick={() => onSave(view)} disabled={busy}>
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
