// An installed Crowler updates itself for real. A server on this computer publishes a made-up next version, and after it one
// that does not work.
//   CROWLER_APP   the app, as for packed.test.ts. A Mac app and an AppImage are copied first; what an installer put there
//               is replaced by the next version, and stays so
//   CROWLER_NEXT  the folder that `npm run next` has filled
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { chmodSync, copyFileSync, createReadStream, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:http'
import type { AddressInfo } from 'node:net'
import { tmpdir } from 'node:os'
import { basename, join } from 'node:path'
import { test } from 'node:test'
import type { Update } from '../src/shared/types'
import { type List, list } from '../list'
import { Crowler, until, wait } from './windows/kit'

const { CROWLER_APP: app = '', CROWLER_NEXT: next = '' } = process.env
const mac = process.platform === 'darwin', NEXT = '99.0.0', BAD = '99.0.1'
const ditto = (...a: string[]) => execFileSync('/usr/bin/ditto', a)
/** The bundle that a program of a Mac app belongs to. */
const bundle = (p: string) => p.slice(0, p.indexOf('.app/') + 4)

/** Puts the app where it may be replaced, and says which program to start. */
function settle(at: string): string {
  if (mac) { ditto(bundle(app), join(at, 'Crowler.app')); return app.replace(bundle(app), join(at, 'Crowler.app')) }
  if (!app.endsWith('.AppImage')) return app
  copyFileSync(app, join(at, basename(app)))
  return join(at, basename(app))
}

/** The file that this Crowler takes for an update, as `BAD`: it can be fetched, and that is all. */
function spoil(name: string, to: string): void {
  const file = join(to, name.replace(NEXT, BAD))
  if (name.endsWith('.zip')) {
    const it = join(to, 'Crowler.app')
    ditto('-x', '-k', join(next, name), to)
    execFileSync('/usr/bin/plutil', ['-replace', 'CFBundleShortVersionString', '-string', BAD, join(it, 'Contents/Info.plist')])
    copyFileSync('/usr/bin/false', join(it, 'Contents/MacOS/Crowler'))
    ditto('-c', '-k', '--keepParent', it, file)
  } else if (name.endsWith('.exe')) copyFileSync(join(process.env.SystemRoot!, 'System32/where.exe'), file)
  else { writeFileSync(file, '#!/bin/sh\nexit 1\n'); chmodSync(file, 0o755) }
}

/** How far the helper came, and what runs, for when it goes wrong. */
function seen(data: string): string {
  const all = process.platform === 'win32'
    ? execFileSync('powershell', ['-NoProfile', '-Command', 'Get-CimInstance Win32_Process | ForEach-Object { "$($_.ProcessId) of $($_.ParentProcessId): $($_.CommandLine)" }'], { encoding: 'utf8' })
    : execFileSync('ps', ['-axww', '-o', 'pid,ppid,etime,command'], { encoding: 'utf8' })
  const at = join(data, 'updates'), has = existsSync(at) ? readdirSync(at, { recursive: true, encoding: 'utf8' }).filter(f => !f.includes('.app')).join(', ') : 'nothing'
  return [`updates: ${has}`, `outcome: ${existsSync(join(at, 'outcome.json')) ? readFileSync(join(at, 'outcome.json'), 'utf8') : 'none'}`, ...all.split('\n').filter(l => /crowler/i.test(l) && !/powershell|node/i.test(l)).map(l => l.trim().slice(0, 300))].join('\n')
}

test('an installed Crowler puts a new version in its place, and goes on with the old one when the new one does not work', { skip: !(app && next) && 'say what with CROWLER_APP and CROWLER_NEXT', timeout: 480_000 }, async t => {
  const at = mkdtempSync(join(tmpdir(), 'crowler-update-')), ending = mac ? /\.zip$/ : process.platform === 'win32' ? /\.exe$/ : app.endsWith('.AppImage') ? /\.AppImage$/ : /\.deb$/
  const name = readdirSync(next).find(f => ending.test(f) && f.includes(NEXT))
  assert.ok(name, `${next} has no file for this kind of app`)
  mkdirSync(join(at, 'apps')); mkdirSync(join(at, 'bad'))
  process.env.CROWLER_APP = settle(join(at, 'apps'))
  const signed = mac && /^designated => .*anchor apple/m.test(execFileSync('/usr/bin/codesign', ['-d', '-r-', bundle(app)], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }))
  let out: List = await list(next, NEXT, '- **More.** It finds more.'), from = next
  const server = createServer((q, r) => {
    const f = join(from, basename(q.url!))
    if (q.url === '/latest/download/crowler.json') r.end(JSON.stringify(out))
    else if (q.url === `/download/v${out.version}/${basename(f)}` && existsSync(f)) { r.setHeader('content-length', statSync(f).size); createReadStream(f).pipe(r) }
    else r.writeHead(404).end()
  })
  await new Promise<void>(go => server.listen(0, '127.0.0.1', go))
  const c = await Crowler.start({ files: { 'plan.txt': 'The crane stands on the west pier.' }, env: { CROWLER_UPDATES: `http://127.0.0.1:${(server.address() as AddressInfo).port}` } })
  let up = true
  const state = () => c.api<Update>('/v1/update'), ask = (what: string) => c.api<Update>('/v1/update', 'POST', { do: what })
  const version = () => c.search.run<string>('window.crowler.ask("about").then(a => a.version)')
  /** Until its window is gone. When something else still holds the line to it, no answer comes, and that is no end. */
  const ended = () => until('its end', () => Promise.race([version().then(() => false, () => true), wait(2000).then(() => false)]), 30_000)
  /** Looks, fetches, and has it put in place. What opens then answers where this one did. */
  const renew = (to: string) => change(to).catch(e => { throw new Error(`${e instanceof Error ? e.message : e}\n${seen(join(c.at, 'data'))}`) })
  const change = async (to: string): Promise<void> => {
    await ask('look')
    await until('word of the new version', async () => (await state()).new?.version === to)
    await until('all of it', async () => { const s = await state(); if (s.download.error) throw new Error(s.download.error); if (!s.ready && !s.download.running) await ask('fetch'); return s.ready }, 180_000)
    await c.search.run('void window.crowler.ask("renew")')
    await ended()
    c.search = await c.page('index.html', 240_000)
    await c.search.until('document.querySelector(".q input")')
  }
  try {
    const old = await version()
    await until('the text', async () => (await c.find('crane')).length === 1)
    await t.test('the new version takes its place, and knows all that this one knew', async () => {
      await renew(NEXT)
      assert.equal(await version(), NEXT)
      const o = (await state()).outcome!
      assert.deepEqual([o.from, o.to, o.error], [old, NEXT, ''])
      assert.equal((await c.find('crane'))[0]?.item.title, 'plan.txt')
      assert.equal(await c.search.run('window.crowler.ask("about").then(a => a.news)'), true)
    })
    await t.test('one that does not work leaves this one where it is, or brings it back', async () => {
      spoil(name, from = join(at, 'bad'))
      out = await list(from, BAD)
      // a signed app takes nothing that others have made or changed, and does not even end for it
      if (signed) { await assert.rejects(renew(BAD), /not signed by the makers of Crowler/); assert.equal(await version(), NEXT); return }
      await renew(BAD)
      assert.equal(await version(), NEXT)
      const s = await state()
      assert.match(s.outcome!.error, mac || name.endsWith('.AppImage') ? /^Version 99\.0\.1 did not start, so version 99\.0\.0 is back\.$/ : /^Your system did not install the new version \(error \d+\)\.$/)
      assert.equal((await c.find('crane'))[0]?.item.title, 'plan.txt')
      // it is not tried again by itself
      await ask('look')
      await until('word of it', async () => (await state()).new?.version === BAD)
      await ask('fetch')
      await until('all of it', async () => (await state()).ready)
      assert.equal((await state()).alone, false)
    })
    await t.test('nothing is left of the others', async () => {
      assert.deepEqual(readdirSync(join(at, 'apps')).filter(f => f.startsWith('.')), [])
      // the files of an AppImage are there for as long as something holds on to it
      const open = () => readFileSync('/proc/mounts', 'utf8').split('\n').filter(l => l.includes('/.mount_Crowler')).length
      if (process.platform === 'linux') await until('the files of the old ones to go', async () => open() <= 1)
    })
  } finally {
    await c.search.run('void window.crowler.ask("quit")').catch(() => { up = false })
    if (up) await ended().catch(() => console.error('Crowler did not end when it was told to.'))
    await c.end()
    server.close(); server.closeAllConnections()
    rmSync(at, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 })
  }
})
