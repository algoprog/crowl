// Loaded before the app when a test works it. What would touch the person's computer (opening a file, the clipboard,
// a window in front of theirs) is only written down.
const { BlockList } = require('node:net')
const { BrowserWindow, app, clipboard, dialog, nativeImage, shell } = require('electron')
// Drawn without the graphics chip. A Mac keeps what it has prepared for the chip in files that all programs of one name
// share, here Electron's, and two that start at the same moment can end up at the same file: the windows of one of them
// then stay empty until the other ends. CROWLER_CHIP=1 for how it is with it.
if (process.platform === 'darwin' && !process.env.CROWLER_CHIP) app.disableHardwareAcceleration()
const note = (...a) => process.stdout.write(`noted ${JSON.stringify(a)}\n`)
shell.openPath = async p => { note('open', p); return '' }
shell.openExternal = async u => { note('address', u) }
shell.showItemInFolder = p => note('folder', p)
clipboard.writeText = t => note('copy', t)
clipboard.write = async items => {
  const png = await items[0].getType('image/png')
  note('copy picture', Object.values(nativeImage.createFromBuffer(Buffer.from(await png.arrayBuffer())).getSize()).join(' x '))
}
// a box is answered with one of its buttons after the other, as named: CROWLER_SAYS="Try again,Quit"
const says = (process.env.CROWLER_SAYS ?? '').split(',')
dialog.showMessageBox = async o => { note('box', o.message, o.detail); return { response: o.buttons.indexOf(says.length > 1 ? says.shift() : says[0]) } }
dialog.showOpenDialog = async () => ({ canceled: !process.env.CROWLER_PICKS, filePaths: process.env.CROWLER_PICKS ? [process.env.CROWLER_PICKS] : [] })
// tests reach no internet: under this one of its names, this computer passes for a public one
const check = BlockList.prototype.check
BlockList.prototype.check = function (at, kind) { return at !== '::ffff:7f00:1' && check.call(this, at, kind) }
// on a Mac: which app is in front, as the system would have it. An ordinary window brings its app there, the search does not
let active = false, hidden = false
app.isActive = () => active
app.isHidden = () => hidden
app.focus = () => { active = true; note('in front') }
app.hide = () => { active = false; hidden = true; note('gone') }
app.show = () => { hidden = false; note('back') }
BrowserWindow.prototype.previewFile = p => note('look', p)
const open = new WeakSet()
BrowserWindow.prototype.show = function () {
  const page = this.webContents.getURL().split('/').slice(3).join('/')
  open.add(this)
  if (page !== 'index.html') active = true
  note('show', page)
}
BrowserWindow.prototype.hide = function () { open.delete(this) }
BrowserWindow.prototype.isVisible = function () { return open.has(this) }
for (const k of ['showInactive', 'focus']) BrowserWindow.prototype[k] = function () {}
app.on('web-contents-created', (_e, w) => {
  // a window that is never shown would stop working
  w.setBackgroundThrottling(false)
  w.focus = () => {}
  w.startDrag = o => note('drag', o.file, o.icon.isEmpty() ? 'without a picture' : 'with a picture')
})
