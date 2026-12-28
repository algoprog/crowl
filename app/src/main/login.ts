import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import type { App } from 'electron'

/** What Crowler is started with when the user only logs in: it stays in the background until it is called. */
export const QUIET = '--quiet'
/**
 * The program to start: of an AppImage the file itself, not what it unpacks for a while. Another AppImage that started
 * this program leaves its own name behind, which does not count.
 */
export function program(env = process.env, me = process.execPath): string {
  return env.APPIMAGE && env.APPDIR && me.startsWith(`${env.APPDIR}/`) ? env.APPIMAGE : me
}

/**
 * What a Linux desktop starts at login. A path is quoted as its rules want, and escaped once more as any text there.
 * Once Crowler is gone from there, the desktop minds the file no more.
 */
export const entry = (path: string) => `[Desktop Entry]
Type=Application
Name=Crowler
Comment=Finds what is on this computer and in your accounts
TryExec=${path.replaceAll('\\', '\\\\')}
Exec="${path.replace(/["\`$\\]/g, '\\$&').replaceAll('\\', '\\\\').replaceAll('%', '%%')}" ${QUIET}
Icon=crowler
Terminal=false
`
const desktop = (app: App, name = 'crowler') => join(app.getPath('appData'), 'autostart', `com.hydor.${name}.desktop`)

/** Whether the system starts Crowler at login. The user can switch it off there too. */
function starts(app: App, system: NodeJS.Platform): boolean {
  if (system === 'linux') return existsSync(desktop(app)) && !/^(Hidden *= *true|X-GNOME-Autostart-enabled *= *false)\s*$/m.test(readFileSync(desktop(app), 'utf8'))
  const s = app.getLoginItemSettings({ args: [QUIET] })
  return system === 'win32' ? s.executableWillLaunchAtLogin : s.openAtLogin
}
function start(app: App, on: boolean, system: NodeJS.Platform): void {
  // what Crowler left there while it was called Crowl would start it a second time
  if (system === 'win32') app.setLoginItemSettings({ openAtLogin: false, args: [QUIET], name: 'Crowl' })
  if (system === 'linux') rmSync(desktop(app, 'crowl'), { force: true })
  if (system !== 'linux') { app.setLoginItemSettings({ openAtLogin: on, args: [QUIET], name: 'Crowler' }); return }
  if (!on) { rmSync(desktop(app), { force: true }); return }
  mkdirSync(dirname(desktop(app)), { recursive: true })
  writeFileSync(desktop(app), entry(program()))
}

/**
 * Has the system start Crowler at login, or no longer. `last` is the program that it was told to start before, and
 * `asked` says that the user has just asked for it here. Gives back whether it starts at login now, and what to
 * remember as `last`: what the user has switched off in the system's own settings stays off.
 */
export function atLogin(app: App, want: boolean, last: string | undefined, asked: boolean, system: NodeJS.Platform = process.platform): { on: boolean; last: string | undefined } {
  const is = starts(app, system)
  if (!want) { if (is) start(app, false, system); return { on: false, last: undefined } }
  if (is && last === program()) return { on: true, last }
  if (!asked && last === program()) return { on: false, last: undefined }
  start(app, true, system)
  return { on: starts(app, system), last: program() }
}

/** Whether the user started it, and did not only log in. */
export const byHand = (app: App) => !process.argv.includes(QUIET) && !(process.platform === 'darwin' && app.getLoginItemSettings().wasOpenedAtLogin)
