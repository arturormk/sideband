// Channel names as the server accepts them (server/src/names.rs): final, since a name is the
// folder the channel's posts live in.
import { t } from './i18n'

const RESERVED = /^(con|prn|aux|nul|com[1-9]|lpt[1-9])$/

/** The name a channel would get from what was typed: lowercase, spaces as dashes. */
export function channelName(typed: string): string {
  return typed.trim().toLowerCase().replace(/\s+/g, '-')
}

/** Why a name can't be used, or null. The server checks the same (names.rs). */
export function nameProblem(name: string, taken: string[]): string | null {
  if (!name) return null
  if (name.length > 64) return t('At most 64 characters.')
  if (!/^[a-z0-9]/.test(name)) return t('Start with a letter or a digit.')
  if (!/^[a-z0-9_-]+$/.test(name)) return t('Only letters a–z, digits, “-” and “_”.')
  if (RESERVED.test(name)) return t('This name is reserved on Windows; pick another.')
  if (taken.includes(name)) return t('There is already a channel with this name (it may be archived).')
  return null
}
