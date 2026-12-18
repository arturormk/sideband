// Channel maps (D23): `geo: [lat, lon, zoom]`. A location is found without a geocoding
// service: typed coordinates, or a link from a map site that carries them.
import type { Geo } from './api'

const NUM = String.raw`(-?\d{1,3}(?:\.\d+)?)`
export const MAX_ZOOM = 19

/** Rounded and wrapped as the server stores it: 6 decimals, longitude −180…180. */
export function normalise(lat: number, lon: number, zoom: number): Geo {
  const r = (v: number) => Math.round(v * 1e6) / 1e6
  let l = r((((lon + 180) % 360) + 360) % 360 - 180)
  if (l === 180) l = -180
  return [r(lat), l === 0 ? 0 : l, Math.max(0, Math.min(MAX_ZOOM, Math.round(zoom)))]
}

export function sameGeo(a: Geo | null, b: Geo | null): boolean {
  return !!a && !!b && a[0] === b[0] && a[1] === b[1] && a[2] === b[2]
}

/** A place from text: `40.4168, -3.7038`, `geo:40.4168,-3.7038?z=15`, or an OpenStreetMap or
 * Google Maps link. The zoom is the link's, when it has one. */
export function parseLocation(text: string): { lat: number; lon: number; zoom: number | null } | null {
  const s = text.trim()
  const ok = (lat: number, lon: number, zoom: number | null) =>
    Number.isFinite(lat) && Number.isFinite(lon) && Math.abs(lat) <= 90 && Math.abs(lon) <= 180
      ? { lat, lon, zoom: zoom !== null && Number.isFinite(zoom) ? Math.max(0, Math.min(MAX_ZOOM, Math.round(zoom))) : null }
      : null
  let m = s.match(new RegExp(String.raw`^${NUM}\s*[,;\s]\s*${NUM}$`))
  if (m) return ok(+m[1], +m[2], null)
  m = s.match(new RegExp(String.raw`^geo:${NUM},${NUM}(?:,[-\d.]+)?(?:;[^?]*)?(?:\?(?:.*&)?z=(\d+(?:\.\d+)?))?`, 'i'))
  if (m) return ok(+m[1], +m[2], m[3] ? +m[3] : null)
  // OpenStreetMap: …#map=15/40.4168/-3.7038, or ?mlat=…&mlon=…
  m = s.match(new RegExp(String.raw`[#&]map=(\d+(?:\.\d+)?)/${NUM}/${NUM}`))
  if (m) return ok(+m[2], +m[3], +m[1])
  let u: URL | null = null
  try {
    u = new URL(s)
  } catch {
    return null
  }
  const p = u.searchParams
  if (p.has('mlat') && p.has('mlon')) return ok(+p.get('mlat')!, +p.get('mlon')!, p.has('zoom') ? +p.get('zoom')! : null)
  // Google Maps: …/@40.4168,-3.7038,15z, or ?q=40.4168,-3.7038 (also ll=, query=).
  m = s.match(new RegExp(String.raw`@${NUM},${NUM}(?:,(\d+(?:\.\d+)?)z)?`))
  if (m) return ok(+m[1], +m[2], m[3] ? +m[3] : null)
  for (const k of ['q', 'll', 'query', 'center']) {
    const v = p.get(k)
    m = v?.match(new RegExp(String.raw`^${NUM}\s*,\s*${NUM}$`)) ?? null
    if (m) return ok(+m[1], +m[2], p.has('z') ? +p.get('z')! : null)
  }
  return null
}

/** The place on openstreetmap.org, with a marker. */
export function osmLink([lat, lon, zoom]: Geo): string {
  return `https://www.openstreetmap.org/?mlat=${lat}&mlon=${lon}#map=${zoom}/${lat}/${lon}`
}

/** The place on Google Maps, with a pin (Maps URLs: from there it can find a route). */
export function googleLink([lat, lon]: Geo): string {
  return `https://www.google.com/maps/search/?api=1&query=${lat},${lon}`
}

/** Coordinates as people write them: `40.4168° N, 3.7038° W`. */
export function formatGeo([lat, lon]: Geo): string {
  const f = (v: number, pos: string, neg: string) => `${Math.abs(v).toFixed(4)}° ${v < 0 ? neg : pos}`
  return `${f(lat, 'N', 'S')}, ${f(lon, 'E', 'W')}`
}
