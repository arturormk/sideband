import { locale } from './i18n'

const sameDay = (a: Date, b: Date) => a.toDateString() === b.toDateString()

/** "14:02", "Tue 14:02", or "3 Dec 14:02": enough to place a post. */
export function when(iso: string, now = new Date()): string {
  const d = new Date(iso)
  if (Number.isNaN(d.getTime())) return iso
  const t = d.toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' })
  if (sameDay(d, now)) return t
  if (now.getTime() - d.getTime() < 6 * 86400e3) {
    return `${d.toLocaleDateString(locale(), { weekday: 'short' })} ${t}`
  }
  const opts: Intl.DateTimeFormatOptions = { day: 'numeric', month: 'short' }
  if (d.getFullYear() !== now.getFullYear()) opts.year = 'numeric'
  return `${d.toLocaleDateString(locale(), opts)} ${t}`
}

const DATED: Intl.DateTimeFormatOptions = {
  weekday: 'short',
  day: 'numeric',
  month: 'short',
  year: 'numeric',
  hour: '2-digit',
  minute: '2-digit',
}

/** "Sat, 26 Dec 2026, 14:02": always the date and its weekday, for going back in time. */
export const dated = (iso: string) => {
  const d = new Date(iso)
  return Number.isNaN(d.getTime()) ? iso : d.toLocaleString(locale(), DATED)
}

export const full = (iso: string) => new Date(iso).toLocaleString(locale())
