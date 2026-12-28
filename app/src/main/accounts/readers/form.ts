import type { From, Work } from '../service'
import { SignedOut } from '../web'

// For services that never promised to stay as they are. When an answer is not what a reader expects, the user hears
// which service and which step, and never what was in the answer.

export class Changed extends Error {
  constructor(service: string, step: string) { super(`${service} answered in a form Crowler does not know (${step}). It may have changed: a newer version of Crowler may help.`) }
}

/** A list that has to be there: without it nothing would be read, and nobody would notice. */
export function list<T extends object>(service: string, step: string, v: unknown): T[] {
  if (!Array.isArray(v)) throw new Changed(service, step)
  return v.filter((x): x is T => x !== null && typeof x === 'object')
}

/** What was sent as JSON inside JSON, or as it is. Null when it is neither. */
export function open<T>(v: unknown): T | null {
  if (typeof v !== 'string') return (v ?? null) as T | null
  try { return JSON.parse(v) as T } catch { return null }
}

/**
 * The same work, but a picture or file that is refused does not count as the end of the sign-in: some are kept by
 * another part of the service, with rules of its own. `tell` says so at the end, when not one could be had. Where the
 * addresses only live for minutes, `where` finds one when it is needed.
 */
export function lenient<C>(w: Work<C>, service: string, where?: (url: string) => Promise<string | null>): { w: Work<C>; tell(): void } {
  let asked = 0, had = 0
  const mild = (get: Work['file']) => async (name: string, from: From) => {
    asked++
    try { const at = where && typeof from === 'string' ? await where(from) : from, got = at && await get(name, at); if (got) had++; return got } catch (e) { if (e instanceof SignedOut) return null; throw e }
  }
  return {
    w: Object.create(w, { picture: { value: mild(w.picture) }, file: { value: mild(w.file) } }) as Work<C>,
    tell: () => { if (asked >= 5 && !had) w.warn(`None of ${asked} pictures and files in ${service} could be fetched. Their messages are there.`) },
  }
}
