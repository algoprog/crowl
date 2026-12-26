import { join } from 'node:path'
import { BrowserWindow, Menu, Tray, app, clipboard, dialog, globalShortcut, ipcMain, nativeImage, nativeTheme, powerMonitor, screen, shell } from 'electron'
import type { Bridge, Config, Status, Told } from '@shared/types'
import { Accounts } from './accounts'
import { signingIn } from './accounts/window'
import { Engine } from './engine'
import { host } from './host'
import { QUIET, atLogin, byHand, program } from './login'
import { act, copyPicture, drag, open, openAddress } from './open'
import { serve } from './pages'
import { state } from './state'
import { Search, openSettings, settingsWindow } from './windows'

const mac = process.platform === 'darwin'
// an error nobody thought of is written down: Electron's box would hold everything up until somebody clicks it away
process.on('uncaughtException', e => console.error('unexpected:', e))
app.setName('Crowl')
if (process.env.CROWL_DATA) app.setPath('userData', process.env.CROWL_DATA)
// the window draws nothing that needs more than one process for its pages
app.commandLine.appendSwitch('disable-features', 'SpareRendererForSitePerProcess')

if (!app.requestSingleInstanceLock()) app.quit()
else void app.whenReady().then(start)

let engine: Engine, accounts: Accounts, search: Search, tray: Tray, config: Config, status: Status | null = null

function tell(t: Told): void {
  for (const w of [search?.win, settingsWindow()]) {
    if (!w || w.isDestroyed()) continue
    const c = w.webContents
    // a page that still opens hears it when it is there
    if (c.isLoadingMainFrame()) c.once('did-finish-load', () => c.send('told', t))
    else c.send('told', t)
  }
}

async function start(): Promise<void> {
  if (mac) app.setActivationPolicy('accessory')
  Menu.setApplicationMenu(menu())
  state.load()
  engine = new Engine(app.getPath('userData'), (ready, error) => {
    tell({ what: 'engine', value: { ready, error } })
    if (!ready && !search) void stuck(error)
  }, () => !state.kept.welcomed && !process.env.CROWL_QUIET)
  engine.start()
  accounts = new Accounts(engine, () => config)
  serve(engine, accounts)
  config = await engine.ask<Config>('GET', '/v1/settings')
  await accounts.tidy()
  search = new Search(config.look, tell)
  tray = new Tray(trayIcon())
  tray.setToolTip('Crowl')
  if (!mac) tray.on('click', () => search.toggle())
  answer()
  obey(config, null)
  void engine.listen('/v1/events', (t: Told) => {
    if (t.what === 'settings') { const old = config; config = t.value; obey(config, old) }
    if (t.what === 'status') { status = t.value; paint() }
    tell(t)
  })
  host(engine, (...a) => accounts.read(...a))
  around()
  begin()
}

/** What is seen first: the first steps, the settings where the user left them, or the search. Nothing after a login. */
function begin(): void {
  const { at, welcomed } = state.kept
  if (at) state.keep({ at: undefined })
  if (process.env.CROWL_QUIET) return
  if (!welcomed) openSettings(at?.startsWith('welcome') ? at : 'welcome')
  else if (byHand(app)) {
    if (at) openSettings(at)
    else search.win.once('ready-to-show', () => search.show())
  }
}

let falls = 0, said = ''
/** The engine does not come up, and there is no window yet to say why. It goes on trying meanwhile. */
async function stuck(why: string): Promise<void> {
  // the first time may be chance, such as an earlier Crowl that is just ending
  if (++falls < 2 || why === said) return
  said = why
  const { response } = await dialog.showMessageBox({ type: 'error', message: 'Crowl could not start', detail: why, buttons: ['Try again', 'Show its folder', 'Quit'], defaultId: 0, cancelId: 2 })
  if (response === 2) { app.quit(); return }
  if (response === 1) { void shell.openPath(app.getPath('userData')); return }
  said = ''
  engine.now()
}

/** Crowl was started again while it runs. */
function called(): void {
  if (!search) { said = ''; engine?.now(); return }
  if (state.kept.welcomed || process.env.CROWL_QUIET) search.show()
  else (settingsWindow() ?? openSettings('welcome')).show()
}

/** Does what the settings say about the app itself. */
function obey(c: Config, old: Config | null): void {
  if (old) void accounts.signOut(old, c).catch(() => {})
  search.look = c.look
  nativeTheme.themeSource = c.look.theme
  const changed = <K extends keyof Config['look']>(k: K) => !old || old.look[k] !== c.look[k]
  if (changed('shortcut') || changed('wall_shortcut')) hear()
  if (changed('start_at_login') && app.isPackaged && !process.env.CROWL_QUIET) atLogin(app, c.look.start_at_login)
  if (changed('in_dock')) {
    if (mac) app.setActivationPolicy(c.look.in_dock ? 'regular' : 'accessory')
    search.win.setSkipTaskbar(!c.look.in_dock)
  }
  paint()
}

/** Listens for the keys that work in every app. */
function hear(): void {
  globalShortcut.unregisterAll()
  for (const [keys, wall] of [[config.look.shortcut, false], [config.look.wall_shortcut, true]] as const) {
    if (!keys) continue
    let wrong = 'is taken by another app'
    try { if (globalShortcut.register(keys, () => search.toggle(wall))) continue } catch { wrong = 'is not a name of keys' }
    tell({ what: 'trouble', value: `${keys} ${wrong}. Choose other keys in Settings, under Look and keys.` })
  }
}

/** The eyes in the menu bar. */
function trayIcon(): Electron.NativeImage {
  const at = join(app.isPackaged ? process.resourcesPath : join(app.getAppPath(), 'build'), 'tray', mac ? 'eyesTemplate.png' : 'eyes.png')
  const i = nativeImage.createFromPath(at)
  if (mac) i.setTemplateImage(true)
  return i
}

function paint(): void {
  if (!tray) return
  const s = status
  const paused = s?.hold === 'paused'
  const line = !s ? 'Starting' : paused ? 'Indexing is paused' : s.reading ? 'Reading…' : s.model.state === 'missing' ? 'Getting ready…' : s.waiting.vectors > 0 ? `${s.waiting.vectors.toLocaleString()} passages still to learn` : `${s.items.toLocaleString()} items, all up to date`
  const pause = (minutes: number) => void engine.ask('POST', '/v1/pause', { minutes })
  tray.setContextMenu(Menu.buildFromTemplate([
    { label: 'Search', accelerator: config?.look.shortcut || undefined, registerAccelerator: false, click: () => search.show() },
    { label: 'Pictures', click: () => search.show(true) },
    { type: 'separator' },
    { label: line, enabled: false },
    paused ? { label: 'Go on indexing', click: () => pause(0) } : { label: 'Pause indexing', submenu: [{ label: 'For an hour', click: () => pause(60) }, { label: 'Until tomorrow', click: () => pause(24 * 60) }, { label: 'Until I say so', click: () => pause(-1) }] },
    { type: 'separator' },
    { label: 'Settings…', click: () => { openSettings('look') } },
    { label: 'Quit Crowl', click: () => app.quit() },
  ]))
}

/** Keys that the system expects in text fields, and in the settings window. */
function menu(): Menu {
  return Menu.buildFromTemplate([
    ...(mac ? [{ role: 'appMenu' as const }] : []),
    { role: 'editMenu' },
    { label: 'Window', submenu: [{ role: 'close' }, { role: 'minimize' }, ...(app.isPackaged ? [] : [{ role: 'reload' as const }, { role: 'toggleDevTools' as const }])] },
  ])
}

async function choose(how: Electron.OpenDialogOptions): Promise<string[]> {
  const w = settingsWindow()
  return (w ? await dialog.showOpenDialog(w, how) : await dialog.showOpenDialog(how)).filePaths
}

/** What the windows may ask. */
function answer(): void {
  const mine = (e: Electron.IpcMainInvokeEvent) => e.senderFrame?.url.startsWith('crowl://app/') === true
  const does: { [K in keyof Bridge]: (...a: Parameters<Bridge[K]>) => ReturnType<Bridge[K]> | Promise<ReturnType<Bridge[K]>> } = {
    hide: () => search.hide(),
    size: as => search.size(as),
    open: (id, how, words) => open(engine, search, id, how, words),
    openAddress: async url => { const wrong = await openAddress(url); if (!wrong) search.hide() },
    copy: text => clipboard.writeText(text),
    copyPicture: (id, chunk) => copyPicture(engine, id, chunk),
    act: (id, n, _words) => act(engine, search, config, id, n),
    drag: id => drag(engine, search, id),
    settings: part => { search.hide(); openSettings(part ?? 'look') },
    folders: () => choose({ properties: ['openDirectory', 'multiSelections', 'createDirectory'] }),
    archives: () => choose({ properties: ['openFile', 'multiSelections'], filters: [{ name: 'Archives', extensions: ['zip'] }] }),
    systemSettings: async address => { if (/^(x-apple\.systempreferences|ms-settings):/.test(address)) await shell.openExternal(address) },
    signIn: (service, id) => accounts.signIn(service, id),
    connect: (service, typed, id) => accounts.connect(service, typed, id),
    signSite: url => accounts.signSite(url),
    signingIn: how => signingIn[how](),
    services: () => accounts.services(),
    openSettingsFile: async () => { await engine.ask('PATCH', '/v1/settings', {}); await shell.openPath(join(app.getPath('userData'), 'settings.json')) },
    showData: async () => { await shell.openPath(app.getPath('userData')) },
    licences: async () => { await shell.openPath(join(app.isPackaged ? process.resourcesPath : join(app.getAppPath(), 'bundle'), 'licences')) },
    relaunch: () => { app.relaunch({ execPath: program(), args: process.argv.slice(1).filter(a => a !== QUIET) }); app.quit() },
    quit: () => app.quit(),
    shortcutWorks: keys => { if (globalShortcut.isRegistered(keys)) return true; try { const ok = globalShortcut.register(keys, () => {}); if (ok) globalShortcut.unregister(keys); return ok } catch { return false } },
    // while keys are being chosen, the ones in use now must reach the settings window too
    record: on => { if (on) globalShortcut.unregisterAll(); else hear() },
    search: () => { settingsWindow()?.close(); search.show() },
    about: () => ({ version: app.getVersion(), electron: process.versions.electron, platform: process.platform, packaged: app.isPackaged }),
    welcomed: async () => { state.keep({ welcomed: true }); await engine.ask('POST', '/v1/pause', { minutes: 0 }) },
  }
  ipcMain.handle('ask', (e, name: keyof Bridge, ...a: unknown[]) => {
    if (!mine(e) || !Object.hasOwn(does, name)) throw new Error('Not here.')
    return (does[name] as (...a: unknown[]) => unknown)(...a)
  })
}

/** Tells the engine how the computer is doing, so that heavy work waits when it should. */
function around(): void {
  let last = ''
  const look = () => {
    // it ends: the windows go before the clock does
    if (state.quitting) return
    const a = { on_battery: powerMonitor.isOnBatteryPower(), idle: powerMonitor.getSystemIdleTime(), locked: powerMonitor.getSystemIdleState(60) === 'locked', open: search.win.isVisible() }
    const now = JSON.stringify({ ...a, idle: a.idle > 120 })
    if (now === last) return
    last = now
    void engine.ask('PUT', '/v1/around', a).catch(() => { last = '' })
  }
  setInterval(look, 5000)
  for (const e of ['on-ac', 'on-battery', 'lock-screen', 'unlock-screen', 'resume'] as const) powerMonitor.on(e as 'on-ac', look)
  search.win.on('show', () => { look(); void engine.ask('POST', '/v1/wake').catch(() => {}) })
  search.win.on('hide', look)
  screen.on('display-removed', () => search.hide())
}

app.on('second-instance', (_e, words) => { if (!words.includes(QUIET)) called() })
app.on('activate', called)
app.on('window-all-closed', () => { /* it stays in the menu bar */ })
app.on('before-quit', e => {
  state.quitting = true
  if (!engine) return
  e.preventDefault()
  const w = settingsWindow()
  if (w) state.keep({ at: new URL(w.webContents.getURL()).hash.slice(1) })
  globalShortcut.unregisterAll()
  for (const w of BrowserWindow.getAllWindows()) w.hide()
  // the windows are not asked to close: one whose page is gone, or does not want to be left, would keep Crowl alive
  void engine.stop().finally(() => app.exit(0))
})
