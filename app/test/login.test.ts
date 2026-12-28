import assert from 'node:assert/strict'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import type { App } from 'electron'
import { atLogin, entry, program } from '../src/main/login'
import { opens } from '../src/main/update'

const me = process.execPath, on = { on: true, last: me }, off = { on: false, last: undefined }

test('on Linux it starts at login by a file of the desktop, and no longer when that is not wanted', () => {
  const at = mkdtempSync(join(tmpdir(), 'crowler-login-')), app = { getPath: () => at } as unknown as App
  const file = join(at, 'autostart/com.hydor.crowler.desktop'), text = () => readFileSync(file, 'utf8')
  try {
    assert.deepEqual(atLogin(app, false, undefined, false, 'linux'), off)
    assert.ok(!existsSync(file))
    // one from the time when Crowler was called Crowl
    const before = join(at, 'autostart/com.hydor.crowl.desktop')
    mkdirSync(join(at, 'autostart'))
    writeFileSync(before, entry('/old/Crowl.AppImage'))
    assert.deepEqual(atLogin(app, true, '/old/Crowl.AppImage', false, 'linux'), on)
    assert.ok(!existsSync(before))
    assert.match(text(), /^\[Desktop Entry\]\nType=Application\nName=Crowler\n[^]*\nExec="[^"]+" --quiet\n/)
    // taken away or switched off by the user, in the system's own settings or in another program for them
    for (const change of [() => rmSync(file), () => writeFileSync(file, `${text()}Hidden=true\n`), () => writeFileSync(file, text().replace('Terminal', 'X-GNOME-Autostart-enabled=false\nTerminal'))]) {
      change()
      const had = existsSync(file) && text()
      assert.deepEqual(atLogin(app, true, me, false, 'linux'), off)
      assert.equal(existsSync(file) && text(), had)
      assert.deepEqual(atLogin(app, true, undefined, true, 'linux'), on)
      assert.equal(text(), entry(me))
    }
    // Crowler was moved, and is found where it is now
    writeFileSync(file, entry('/old/Crowler.AppImage'))
    assert.deepEqual(atLogin(app, true, '/old/Crowler.AppImage', false, 'linux'), on)
    assert.equal(text(), entry(me))
    assert.deepEqual(atLogin(app, false, me, true, 'linux'), off)
    assert.ok(!existsSync(file))
  } finally { rmSync(at, { recursive: true }) }
})

test('a path with signs of its own is quoted for the desktop', () => {
  const line = (name: string, path: string) => new RegExp(`^${name}=(.*)$`, 'm').exec(entry(path))![1]
  assert.equal(line('Exec', '/opt/Crowler/crowler'), '"/opt/Crowler/crowler" --quiet')
  assert.equal(line('Exec', '/home/a b/100% $me/Crowler.AppImage'), String.raw`"/home/a b/100%% \\$me/Crowler.AppImage" --quiet`)
  assert.equal(line('Exec', String.raw`/x/a\b"c`), String.raw`"/x/a\\\\b\\"c" --quiet`)
  assert.equal(line('TryExec', String.raw`/x/a b\c`), String.raw`/x/a b\\c`)
})

test('elsewhere the system is asked, only when something changes, and what is switched off there stays off', () => {
  for (const system of ['darwin', 'win32'] as const) {
    const asked: boolean[] = []
    let is = false, allowed = true
    const app = { getLoginItemSettings: () => (system === 'darwin' ? { openAtLogin: is } : { openAtLogin: true, executableWillLaunchAtLogin: is }), setLoginItemSettings: (s: { openAtLogin: boolean; args: string[]; name: string }) => { assert.deepEqual(s.args, ['--quiet']); if (s.name === 'Crowl') { assert.ok(!s.openAtLogin && system === 'win32'); return } asked.push(s.openAtLogin); is = s.openAtLogin && allowed } } as unknown as App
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
  assert.equal(program({ APPIMAGE: '/home/a/Crowler.AppImage', APPDIR: '/tmp/.mount_Crowler1' }, '/tmp/.mount_Crowler1/crowler'), '/home/a/Crowler.AppImage')
  assert.equal(program({ APPIMAGE: '/home/a/Files.AppImage', APPDIR: '/tmp/.mount_Files1' }, '/opt/Crowler/crowler'), '/opt/Crowler/crowler')
  assert.equal(program({}, '/opt/Crowler/crowler'), '/opt/Crowler/crowler')
})

test('after an update it is opened as it was before, or in the background', () => {
  const env = { CROWLER_DATA: '/tmp/a b', PATH: '/bin' }
  assert.deepEqual(opens(false, 'linux', '/a/Crowler.AppImage', ['--no-sandbox', '--quiet'], env), ['/a/Crowler.AppImage', '--no-sandbox'])
  assert.deepEqual(opens(true, 'win32', 'C:\\Crowler\\Crowler.exe', [], env), ['C:\\Crowler\\Crowler.exe', '--quiet'])
  assert.deepEqual(opens(true, 'darwin', '/Applications/Crowler.app/Contents/MacOS/Crowler', [], {}), ['/usr/bin/open', '-n', '-W', '-g', '-a', '/Applications/Crowler.app', '--args', '--quiet'])
  assert.deepEqual(opens(false, 'darwin', '/Applications/Crowler.app/Contents/MacOS/Crowler', [], env), ['/usr/bin/open', '-n', '-W', '--env', 'CROWLER_DATA=/tmp/a b', '-a', '/Applications/Crowler.app'])
})
