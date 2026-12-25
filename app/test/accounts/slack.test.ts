import assert from 'node:assert/strict'
import { test } from 'node:test'
import { slack } from '../../src/main/accounts/readers/slack'
import { Web } from '../../src/main/accounts/web'
import { Shelf } from './kit'
import { acme, ago } from './worlds/slack'

test('knows who is signed in, and when nobody is', async () => {
  const a = acme()
  assert.deepEqual(await slack.who(new Web(a.fetch, 0, undefined, a.window), '', { server: '', address: '' }), { name: 'Acme', me: '' })
  await assert.rejects(slack.who(new Web(a.fetch, 0, undefined, { ...a.window, cookie: async () => null }), '', { server: '', address: '' }), /sign-in has ended/)
  assert.equal(await slack.who(new Web(a.fetch, 0, undefined, { ...a.window, run: async () => null as never }), '', { server: '', address: '' }), null)
})

test('reads channels, threads, talks between people, pictures and files', async () => {
  const a = acme(), s = new Shelf()
  await s.read(slack, a.fetch, { window: a.window })
  const first = s.item(`C1:${ago(3000)}`)
  assert.deepEqual([first.title, first.place, first.kind, first.people], ['#general', 'Acme', 'message', ['Ana Li']])
  assert.equal(s.text(`C1:${ago(3000)}`), 'Ana Li: Who has the map of the harbour (https://maps.example/x)?\nMe: It is with @Bo Kim & the captain, see #charts')
  assert.equal(first.url, `https://acme.slack.com/archives/C1/p${ago(3000).replace('.', '')}`)
  // the thread is one talk, and its first message is not said twice
  assert.equal(s.text(`C1/${ago(60)}:${ago(60)}`), 'Bo Kim: Plan for Sunday?\nMe: At ten, by the clock tower.')
  const late = s.item(`C1:${ago(30)}`)
  assert.ok(s.text(late.id).includes('weather: Storm warning\nWind from the north\nForce: 9'))
  assert.deepEqual(late.parts!.filter(p => p.picture).map(p => [p.picture, p.text]), [['F1.png', 'Ana Li: The old pier']])
  assert.ok(s.pictures.has('F1.png'))
  const f = s.item('file:F2')
  assert.deepEqual([f.title, f.file, f.place, f.author, f.kind], ['Plan of the pier', 'F2/plan.pdf', 'Acme / #general', 'Ana Li', undefined])
  // people: one met later, and three by their names
  assert.deepEqual([s.item(`D1:${ago(10)}`).title, s.item(`G1:${ago(4000)}`).title], ['Cy New', 'Ana Li, Bo Kim'])
  assert.equal(s.items.size, 6)
})

test('asks only where something is new', async () => {
  const a = acme(), s = new Shelf()
  await s.read(slack, a.fetch, { window: a.window })
  a.asked.length = 0
  await s.read(slack, a.fetch, { window: a.window })
  assert.deepEqual([a.asks(), s.put], [[], []])

  // the last talk goes on, in the same item
  a.world.said.C1!.push({ ts: ago(5), user: 'U1', text: 'Take the small boat.' })
  await s.read(slack, a.fetch, { window: a.window })
  assert.deepEqual([a.asks(), s.put], [['conversations.history', '/f1.png'], [`C1:${ago(30)}`]])
  assert.ok(s.text(`C1:${ago(30)}`).endsWith('Me: Take the small boat.\nAna Li: The old pier'))

  // hours later threads are looked at again: an answer to an older one
  a.world.said.C1![3]!.latest_reply = ago(1)
  a.world.threads[ago(60)]!.push({ ts: ago(1), user: 'U2', text: 'I bring the bread.' })
  const c = JSON.parse(s.cursor)
  c.at.chats['T1/C1'].looked = 0
  s.cursor = JSON.stringify(c)
  await s.read(slack, a.fetch, { window: a.window })
  assert.deepEqual(s.put, [`C1/${ago(60)}:${ago(60)}`])
  assert.ok(s.text(`C1/${ago(60)}:${ago(60)}`).includes('Ana Li: I bring the bread.'))

  // the message a talk began with is deleted: no copy of it stays
  a.world.said.C1 = a.world.said.C1!.filter(m => m.ts !== ago(30)).concat({ ts: ago(0), user: 'U3', text: 'Ahoy' })
  await s.read(slack, a.fetch, { window: a.window })
  assert.ok(!s.items.has(`C1:${ago(30)}`) && s.text(`C1:${ago(29)}`).includes('Bo Kim: Ahoy'))
})

test('goes on without the list of what is new, and leaves out what the user does not want', async () => {
  const a = acme(), s = new Shelf()
  a.world.counts = false
  await s.read(slack, a.fetch, { window: a.window, account: { skip: ['general'] } })
  assert.deepEqual([...s.items.keys()].map(k => k.split(':')[0]).sort(), ['D1', 'G1'])
  await s.read(slack, a.fetch, { window: a.window, account: { keep: ['#general'] } })
  assert.ok(s.put.every(k => k.startsWith('C1') || k === 'file:F2') && s.put.length === 4)
})

test('says so when the sign-in has ended', async () => {
  const a = acme(), s = new Shelf()
  a.teams.T1.token = 'xoxc-old'
  await assert.rejects(s.read(slack, a.fetch, { window: a.window }), /sign-in has ended/)
})
