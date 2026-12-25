import assert from 'node:assert/strict'
import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import type { App } from 'electron'
import { atLogin, entry } from '../src/main/login'

test('on Linux it starts at login by a file of the desktop, and no longer when that is not wanted', () => {
  const at = mkdtempSync(join(tmpdir(), 'crowl-login-')), app = { getPath: () => at } as unknown as App
  const file = join(at, 'autostart/com.hydor.crowl.desktop')
  try {
    atLogin(app, false, 'linux')
    assert.ok(!existsSync(file))
    atLogin(app, true, 'linux')
    assert.match(readFileSync(file, 'utf8'), /^\[Desktop Entry\]\nType=Application\nName=Crowl\n[^]*\nExec="[^"]+" --quiet\n/)
    atLogin(app, false, 'linux')
    assert.ok(!existsSync(file))
  } finally { rmSync(at, { recursive: true }) }
})

test('a path with signs of its own is quoted for the desktop', () => {
  const exec = (path: string) => /^Exec=(.*)$/m.exec(entry(path))![1]
  assert.equal(exec('/opt/Crowl/crowl'), '"/opt/Crowl/crowl" --quiet')
  assert.equal(exec('/home/a b/100% $me/Crowl.AppImage'), String.raw`"/home/a b/100%% \\$me/Crowl.AppImage" --quiet`)
  assert.equal(exec(String.raw`/x/a\b"c`), String.raw`"/x/a\\\\b\\"c" --quiet`)
})

test('elsewhere the system is asked, and only when something changes', () => {
  const asked: unknown[] = []
  let on = false
  const app = { getLoginItemSettings: () => ({ openAtLogin: on }), setLoginItemSettings: (s: { openAtLogin: boolean }) => { asked.push(s); on = s.openAtLogin } } as unknown as App
  for (const want of [false, true, true, false]) atLogin(app, want, 'darwin')
  assert.deepEqual(asked, [{ openAtLogin: true, args: ['--quiet'] }, { openAtLogin: false, args: ['--quiet'] }])
})
