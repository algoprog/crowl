import assert from 'node:assert/strict'
import { test } from 'node:test'
import { notionWindow } from '../../src/main/accounts/readers/notion-window'
import { Web } from '../../src/main/accounts/web'
import { Shelf } from './kit'
import { acme, no } from './worlds/notion-window'

const NOBODY = { server: '', address: '' }
/** As if the last look at everything was days ago. */
const later = (s: Shelf) => { const c = JSON.parse(s.cursor); for (const k of Object.values(c.at) as { looked: number }[]) k.looked = 1; s.cursor = JSON.stringify(c) }

test('knows who is signed in, and when nobody is', async () => {
  const a = acme(), who = (f = a.fetch) => notionWindow.who(new Web(f, 0, undefined, a.window), '', NOBODY)
  assert.deepEqual(await who(), { name: 'Acme', me: no('me') })
  // the window closes also when Notion answers in a new form: the reading says so then
  assert.deepEqual(await who(async () => Response.json([1])), { name: 'Notion', me: '' })
  await assert.rejects(who(async () => new Response('', { status: 401 })), /sign-in has ended/)
  a.world.cookie = null
  assert.equal(await who(), null)
  await assert.rejects(new Shelf().read(notionWindow, a.fetch, { window: a.window }), /sign-in has ended/)
})

test('reads pages, what is folded away, databases, comments, pictures and files', async () => {
  const a = acme(), s = new Shelf()
  await s.read(notionWindow, a.fetch, { window: a.window })
  assert.deepEqual(s.warnings, [])
  const p = s.item(no('boat'))
  assert.deepEqual([p.title, p.kind, p.place, p.author, p.people, p.url], ['Boats', 'note', 'Acme', 'Ana Li', ['Ana Li', 'Bo Kim'], `https://app.notion.com/${no('boat').replaceAll('-', '')}`])
  assert.equal(p.parts![0]!.text, ['We met @Bo Kim on 2026-03-02 about the pier', '[x] Paint it', 'More', '  Folded away', 'The old pier', 'plan.pdf', '1. First', '2. Second', 'Length\t4 m', 'Rope', 'Fleet', '', 'Comments:', 'Bo Kim: Which one first?', '', 'Files: plan.pdf'].join('\n'))
  assert.deepEqual(p.parts!.filter(x => x.picture).map(x => [x.picture, x.text]), [[`${no('boat')}.0/pier.png`, 'The old pier']])
  const f = s.item(`file:${no('boat')}.1`)
  assert.deepEqual([f.title, f.file, f.place], ['plan.pdf', `${no('boat')}.1/plan.pdf`, 'Acme / Boats'])
  assert.deepEqual([s.item(no('sub')).place, s.item(no('sub')).starred, s.text(no('sub'))], ['Acme / Boats', true, 'We need rope.'])
  assert.deepEqual([s.item(no('db')).title, s.text(no('db'))], ['Fleet', 'All our boats\nColumns: Name, Status, Captain, Insured'])
  // rows are pages with what is in their columns
  assert.deepEqual([s.item(no('row1')).title, s.item(no('row1')).place, s.text(no('row1'))], ['Anna', 'Acme / Boats / Fleet', 'Status: Ready\nCaptain: Bo Kim\nInsured: yes'])
  assert.equal(s.text(no('row2')), 'She leaks.')
  // the search did not name this one
  assert.equal(s.item(no('old')).title, 'Long ago')
  assert.equal(s.items.size, 7)
  assert.ok(a.asked.every(x => x.url.host !== 'strange.example'))
})

test('asks only for what changed, and finds out what is gone', async () => {
  const a = acme(), s = new Shelf(), again = async () => { a.asked.length = 0; await s.read(notionWindow, a.fetch, { window: a.window }); return a.asks() }
  await again()
  assert.deepEqual([await again(), s.put], [['getSpaces', 'search'], []])

  a.edit('sub', {})
  a.edit('sub1', { properties: { title: [['We have rope.']] } })
  assert.deepEqual([(await again()).filter(x => x === 'loadPageChunk').length, s.put, s.text(no('sub'))], [1, [no('sub')], 'We have rope.'])

  // a day later: a row is new, one was changed, a page is thrown away with its file
  a.world.block.push(a.block('row3', 'page', 'coll', { properties: { title: [['Clara']] } }, 'collection'))
  a.edit('row1', { properties: { title: [['Anna II']] } })
  a.edit('boat', { alive: false })
  later(s)
  await again()
  assert.deepEqual([s.put.sort(), s.gone.sort()], [[no('row1'), no('row3')].sort(), [no('boat'), `file:${no('boat')}.1`].sort()])
  assert.equal(s.item(no('row1')).title, 'Anna II')
})

test('goes on where it was stopped, and keeps to what the user wants', async () => {
  const a = acme(), s = new Shelf(), stop = new AbortController()
  let n = 0
  await s.read(notionWindow, async (url, init) => { if (url.endsWith('loadPageChunk') && ++n > 3) stop.abort(); return a.fetch(url, init) }, { window: a.window, stop: stop.signal })
  assert.ok(s.done === 'part' && s.items.size > 0 && s.items.size < 7)
  await s.read(notionWindow, a.fetch, { window: a.window })
  assert.equal(s.items.size, 7)

  const t = new Shelf()
  await t.read(notionWindow, a.fetch, { window: a.window, account: { keep: ['Fleet'] } })
  assert.deepEqual([...t.items.keys()].sort(), ['db', 'row1', 'row2'].map(no).sort())
  a.asked.length = 0
  await t.read(notionWindow, a.fetch, { window: a.window, account: { keep: ['Fleet'] } })
  assert.deepEqual(a.asks(), ['getSpaces', 'search'])
})

test('says which part has changed its form, and never empties the shelf for it', async () => {
  const a = acme(), s = new Shelf(), but = (what: string, v: unknown) => async (url: string, init: Parameters<typeof a.fetch>[1]) => (url.endsWith(what) ? Response.json(v) : a.fetch(url, init))
  await assert.rejects(s.read(notionWindow, but('search', { found: ['secret'] }), { window: a.window }), /^Error: Notion answered in a form Crowler does not know \(search\)\./)
  await assert.rejects(s.read(notionWindow, but('getSpaces', {}), { window: a.window }), /\(workspaces\)/)
  await s.read(notionWindow, a.fetch, { window: a.window })
  later(s)
  a.edit('sub1', { properties: { title: [['Rope is here.']] } })
  a.edit('sub', {})
  await s.read(notionWindow, but('syncRecordValuesMain', { records: {} }), { window: a.window })
  assert.deepEqual([s.items.size, s.put, s.warnings.length], [7, [no('sub')], 2])
  assert.match(s.warnings.join(' '), /\(records\).*did not say which pages of Acme are gone/)
})
