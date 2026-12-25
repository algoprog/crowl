import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import type { App } from 'electron'

/** What Crowl is started with when the user only logs in: it stays in the background until it is called. */
export const QUIET = '--quiet'
/** The program to start: of an AppImage the file itself, not what it unpacks for a while. */
export const program = () => process.env.APPIMAGE ?? process.execPath

/** What a Linux desktop starts at login. A path is quoted as its rules want, and escaped once more as any text there. */
export const entry = (path: string) => `[Desktop Entry]
Type=Application
Name=Crowl
Comment=Finds what is on this computer and in your accounts
Exec="${path.replace(/["\`$\\]/g, '\\$&').replaceAll('\\', '\\\\').replaceAll('%', '%%')}" ${QUIET}
Icon=crowl
Terminal=false
`

/** Starts Crowl when the user logs in, or no longer. */
export function atLogin(app: App, on: boolean, system: NodeJS.Platform = process.platform): void {
  if (system !== 'linux') {
    const args = [QUIET]
    if (app.getLoginItemSettings({ args }).openAtLogin !== on) app.setLoginItemSettings({ openAtLogin: on, args })
    return
  }
  const file = join(app.getPath('appData'), 'autostart', 'com.hydor.crowl.desktop'), had = existsSync(file) ? readFileSync(file, 'utf8') : ''
  if (on && had !== entry(program())) {
    mkdirSync(dirname(file), { recursive: true })
    writeFileSync(file, entry(program()))
  }
  if (!on && had) rmSync(file)
}

/** Whether the user started it, and did not only log in. */
export const byHand = (app: App) => !process.argv.includes(QUIET) && !(process.platform === 'darwin' && app.getLoginItemSettings().wasOpenedAtLogin)
