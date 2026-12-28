import { readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { app } from 'electron'

interface Kept {
  /** The size the search window was given by hand. */
  size?: [number, number]
  /** The first steps were gone through. */
  welcomed?: boolean
  /** The program that the system was told to start at login. */
  login?: string | undefined
  /** The version that ran last. */
  version?: string
  /** What changed in it was not looked at yet. */
  news?: boolean
  /** The user wants it to stay where it was opened from, such as the downloads. */
  stays?: boolean
  /** The part of the settings that was open when Crowler ended: the user may have had to start it again. */
  at?: string | undefined
}

/** Small things the app remembers for itself; what the user decides is in `settings.json`. */
export const state = {
  quitting: false,
  kept: {} as Kept,
  load(): void {
    try { this.kept = JSON.parse(readFileSync(join(app.getPath('userData'), 'window.json'), 'utf8')) } catch { /* the first time */ }
  },
  keep(k: Partial<Kept>): void {
    Object.assign(this.kept, k)
    try { writeFileSync(join(app.getPath('userData'), 'window.json'), JSON.stringify(this.kept)) } catch { /* next time, then */ }
  },
}
