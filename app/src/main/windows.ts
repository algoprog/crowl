import { join } from 'node:path'
import { app, BrowserWindow, type Display, screen } from 'electron'
import type { Look, Told } from '@shared/types'
import { patience } from './again'
import { state } from './state'

const mac = process.platform === 'darwin', windows = process.platform === 'win32'
const HOME = 'crowl://app/'
const BAR = 66

/** Linux asks each window for its icon; elsewhere it is the app's own. */
export const icon = process.platform === 'linux' ? { icon: app.isPackaged ? join(process.resourcesPath, 'icon.png') : join(app.getAppPath(), 'build/icons/256x256.png') } : {}

const web = () => ({ preload: join(import.meta.dirname, '../preload/index.cjs'), sandbox: true, contextIsolation: true, nodeIntegration: false, spellcheck: false })

/** Windows of the app go nowhere else and open nothing. One whose page falls opens it again. */
function tie(w: BrowserWindow): void {
  const c = w.webContents, rest = patience()
  // opening itself again, as while it is written, is all it may do
  c.on('will-navigate', e => { if (e.url.split('#')[0] !== c.getURL().split('#')[0]) e.preventDefault() })
  c.setWindowOpenHandler(() => ({ action: 'deny' }))
  c.on('will-attach-webview', e => e.preventDefault())
  c.on('render-process-gone', () => { setTimeout(() => { if (!state.quitting && !c.isDestroyed()) c.reload() }, rest()) })
}

/** The search window: made once, kept hidden, and shown over whatever is open. */
export class Search {
  readonly win: BrowserWindow
  #as: 'bar' | 'full' | 'wall' = 'full'
  #hidden = 0
  /** Where the user dragged it to, by display, until the app ends. */
  #put = new Map<number, [number, number]>()
  #placing = false

  look: Look
  readonly tell: (t: Told) => void

  constructor(look: Look, tell: (t: Told) => void) {
    this.look = look
    this.tell = tell
    const glass = mac ? { type: 'panel', vibrancy: 'popover' as const, visualEffectState: 'active' as const, backgroundColor: '#00000000' } : windows ? { backgroundMaterial: 'acrylic' as const } : { backgroundColor: '#182124' }
    this.win = new BrowserWindow({
      width: 920, height: 660, minWidth: 620, minHeight: BAR, show: false, frame: false, fullscreenable: false, minimizable: false, maximizable: false,
      skipTaskbar: true, alwaysOnTop: true, title: 'Crowl', enableLargerThanScreen: true, ...icon, ...glass,
      // stays drawn while it is put away, so that it is there at once
      webPreferences: { ...web(), backgroundThrottling: false },
    })
    tie(this.win)
    this.win.setAlwaysOnTop(true, mac ? 'modal-panel' : 'normal')
    if (mac) this.win.setVisibleOnAllWorkspaces(true, { visibleOnFullScreen: true, skipTransformProcessType: true })
    this.win.on('blur', () => { if (this.look.close_on_blur && !this.win.webContents.isDevToolsOpened()) this.hide() })
    this.win.on('close', e => { if (!state.quitting) { e.preventDefault(); this.hide() } })
    this.win.on('resized', () => { if (this.#as === 'full') { const [w, h] = this.win.getSize() as [number, number]; state.keep({ size: [w, h] }) } })
    this.win.on('moved', () => { if (!this.#placing && this.#as !== 'wall') this.#put.set(this.#display().id, this.win.getPosition() as [number, number]) })
    void this.win.loadURL(`${HOME}index.html`)
  }

  #display(): Display { return screen.getDisplayMatching(this.win.getBounds()) }

  #place(d: Display): void {
    this.#placing = true
    if (this.#as === 'wall') {
      this.win.setResizable(false)
      this.win.setBounds(d.bounds)
    } else {
      const a = d.workArea
      const [w, h] = state.kept.size ?? [Math.round(920 * this.look.scale), Math.round(660 * this.look.scale)]
      const width = Math.min(w, a.width - 32), full = Math.min(h, a.height - 48)
      const [x, y] = this.#put.get(d.id) ?? [Math.round(a.x + (a.width - width) / 2), Math.round(a.y + (this.look.position === 'center' ? (a.height - full) / 2 : (a.height - full) * 0.4))]
      this.win.setResizable(this.#as === 'full')
      this.win.setBounds({ x, y, width, height: this.#as === 'bar' ? BAR : full })
    }
    setTimeout(() => { this.#placing = false }, 60)
  }

  size(as: 'bar' | 'full' | 'wall'): void {
    if (as === this.#as) return
    this.#as = as
    this.#place(this.#display())
    if (mac) this.win.setHasShadow(as !== 'wall')
  }

  show(wall = false): void {
    if (wall !== (this.#as === 'wall')) this.#as = wall ? 'wall' : 'full'
    this.#place(screen.getDisplayNearestPoint(screen.getCursorScreenPoint()))
    this.tell({ what: 'shown', value: { wall, again: Date.now() - this.#hidden < this.look.remember_seconds * 1000 } })
    this.win.show()
    this.win.focus()
  }

  hide(): void {
    if (!this.win.isVisible()) return
    this.#hidden = Date.now()
    this.win.hide()
    this.tell({ what: 'hidden', value: null })
    if (this.#as === 'wall') this.#as = 'full'
  }

  toggle(wall = false): void {
    if (this.win.isVisible() && this.win.isFocused() && wall === (this.#as === 'wall')) this.hide()
    else this.show(wall)
  }
}

let settings: BrowserWindow | null = null
/** Settings, and the first steps, in an ordinary window. */
export function openSettings(part: string): BrowserWindow {
  if (settings) {
    settings.webContents.send('told', { what: 'go', value: part } satisfies Told)
    settings.show()
    settings.focus()
    return settings
  }
  const s = new BrowserWindow({
    width: 980, height: 700, minWidth: 720, minHeight: 480, show: false, title: 'Crowl', fullscreenable: false, ...icon,
    ...(mac ? { titleBarStyle: 'hiddenInset' as const, trafficLightPosition: { x: 18, y: 19 }, vibrancy: 'sidebar' as const, backgroundColor: '#00000000' } : { autoHideMenuBar: true, ...(windows ? { backgroundMaterial: 'mica' as const } : {}) }),
    webPreferences: web(),
  })
  tie(s)
  s.once('ready-to-show', () => { s.show(); s.focus() })
  s.on('closed', () => { settings = null })
  void s.loadURL(`${HOME}settings.html#${part}`)
  settings = s
  return s
}
export const settingsWindow = () => settings
