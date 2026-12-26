import assert from 'node:assert/strict'
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import type { App } from 'electron'
import { atLogin, entry, program } from '../src/main/login'
import { opens } from '../src/main/update'

const me = process.execPath, on = { on: true, last: me }, off = { on: false, last: undefined }

test('on Linux it starts at login by a file of the desktop, and no longer when that is not wanted', () => {
  const at = mkdtempSync(join(tmpdir(), 'crowl-login-')), app = { getPath: () => at } as unknown as App
  const file = join(at, 'autostart/com.hydor.crowl.desktop'), text = () => readFileSync(file, 'utf8')
  try {
    assert.deepEqual(atLogin(app, false, undefined, false, 'linux'), off)
    assert.ok(!existsSync(file))
    assert.deepEqual(atLogin(app, true, undefined, false, 'linux'), on)
    assert.match(text(), /^\[Desktop Entry\]\nType=Application\nName=Crowl\n[^]*\nExec="[^"]+" --quiet\n/)
    // taken away or switched off by the user, in the system's own settings or in another program for them
    for (const change of [() => rmSync(file), () => writeFileSync(file, `${text()}Hidden=true\n`), () => writeFileSync(file, text().replace('Terminal', 'X-GNOME-Autostart-enabled=false\nTerminal'))]) {
      change()
      const had = existsSync(file) && text()
      assert.deepEqual(atLogin(app, true, me, false, 'linux'), off)
      assert.equal(existsSync(file) && text(), had)
      assert.deepEqual(atLogin(app, true, undefined, true, 'linux'), on)
      assert.equal(text(), entry(me))
    }
    // Crowl was moved, and is found where it is now
    writeFileSync(file, entry('/old/Crowl.AppImage'))
    assert.deepEqual(atLogin(app, true, '/old/Crowl.AppImage', false, 'linux'), on)
    assert.equal(text(), entry(me))
    assert.deepEqual(atLogin(app, false, me, true, 'linux'), off)
    assert.ok(!existsSync(file))
  } finally { rmSync(at, { recursive: true }) }
})

test('a path with signs of its own is quoted for the desktop', () => {
  const line = (name: string, path: string) => new RegExp(`^${name}=(.*)$`, 'm').exec(entry(path))![1]
  assert.equal(line('Exec', '/opt/Crowl/crowl'), '"/opt/Crowl/crowl" --quiet')
  assert.equal(line('Exec', '/home/a b/100% $me/Crowl.AppImage'), String.raw`"/home/a b/100%% \\$me/Crowl.AppImage" --quiet`)
  assert.equal(line('Exec', String.raw`/x/a\b"c`), String.raw`"/x/a\\\\b\\"c" --quiet`)
  assert.equal(line('TryExec', String.raw`/x/a b\c`), String.raw`/x/a b\\c`)
})

test('elsewhere the system is asked, only when something changes, and what is switched off there stays off', () => {
  for (const system of ['darwin', 'win32'] as const) {
    const asked: boolean[] = []
    let is = false, allowed = true
    const app = { getLoginItemSettings: () => (system === 'darwin' ? { openAtLogin: is } : { openAtLogin: true, executableWillLaunchAtLogin: is }), setLoginItemSettings: (s: { openAtLogin: boolean; args: string[] }) => { assert.deepEqual(s.args, ['--quiet']); asked.push(s.openAtLogin); is = s.openAtLogin && allowed } } as unknown as App
    assert.deepEqual(atLogin(app, true, undefined, false, system), on)
    assert.deepEqual(atLogin(app, true, me, false, system), on)
    is = false
    assert.deepEqual(atLogin(app, true, me, false, system), off)
    assert.deepEqual(asked, [true])
    assert.deepEqual(atLogin(app, false, undefined, false, system), off)
    // asked for again, but the system does not allow it
    allowed = false
    assert.deepEqual(atLogin(app, true, undefined, true, system), { on: false, last: me })
    allowed = true
    assert.deepEqual(atLogin(app, true, undefined, true, system), on)
    assert.deepEqual(atLogin(app, false, me, true, system), off)
    assert.deepEqual(asked, [true, true, true, false])
  }
})

test('of an AppImage the file is started, and not one that another program left behind', () => {
  assert.equal(program({ APPIMAGE: '/home/a/Crowl.AppImage', APPDIR: '/tmp/.mount_Crowl1' }, '/tmp/.mount_Crowl1/crowl'), '/home/a/Crowl.AppImage')
  assert.equal(program({ APPIMAGE: '/home/a/Files.AppImage', APPDIR: '/tmp/.mount_Files1' }, '/opt/Crowl/crowl'), '/opt/Crowl/crowl')
  assert.equal(program({}, '/opt/Crowl/crowl'), '/opt/Crowl/crowl')
})

test('after an update it is opened as it was before, or in the background', () => {
  const env = { CROWL_DATA: '/tmp/a b', PATH: '/bin' }
  assert.deepEqual(opens(false, 'linux', '/a/Crowl.AppImage', ['--no-sandbox', '--quiet'], env), ['/a/Crowl.AppImage', '--no-sandbox'])
  assert.deepEqual(opens(true, 'win32', 'C:\\Crowl\\Crowl.exe', [], env), ['C:\\Crowl\\Crowl.exe', '--quiet'])
  assert.deepEqual(opens(true, 'darwin', '/Applications/Crowl.app/Contents/MacOS/Crowl', [], {}), ['/usr/bin/open', '-n', '-W', '-g', '-a', '/Applications/Crowl.app', '--args', '--quiet'])
  assert.deepEqual(opens(false, 'darwin', '/Applications/Crowl.app/Contents/MacOS/Crowl', [], env), ['/usr/bin/open', '-n', '-W', '--env', 'CROWL_DATA=/tmp/a b', '-a', '/Applications/Crowl.app'])
})
