import assert from 'node:assert/strict'
import { test } from 'node:test'
import { outlookHome, outlookWork } from '../../src/main/accounts/readers/outlook'
import { hash } from '../../src/main/accounts/service'
import { Web } from '../../src/main/accounts/web'
import { Shelf } from './kit'
import { kept } from './worlds/microsoft'
import { box, mail } from './worlds/outlook'

const NOBODY = { server: '', address: '' }, FILE = `file:${hash('M1')}.0`

test('knows who is signed in, and when nobody is', async () => {
  const a = box(), who = () => outlookWork.who(new Web(a.fetch, 0, undefined, a.window), '', NOBODY)
  assert.deepEqual(await who(), { name: 'me@acme.example', me: 'me@acme.example' })
  a.pages.at['outlook.office.com'] = {}
  assert.equal(await who(), null)
})

test('reads mail of every folder but the thrown away, with attachments and without what is quoted', async () => {
  const a = box(), s = new Shelf()
  await s.read(outlookWork, a.fetch, { window: a.window })
  assert.deepEqual(s.warnings, [])
  assert.deepEqual([...s.items.keys()].sort(), ['mail:M1', 'mail:M2', 'mail:M3', 'mail:M4', FILE, `event:${hash('E1')}`, `event:${hash('E2')}`].sort())
  const m = s.item('mail:M1')
  assert.deepEqual([m.title, m.kind, m.place, m.author, m.people, m.starred, m.url], ['Plan of the pier', 'mail', 'Inbox', 'Ana Li', ['Ana Li', 'Me Myself', 'Bo Kim'], true, 'https://outlook.office365.com/owa/?ItemID=M1'])
  assert.equal(s.text('mail:M1').trim(), 'Here it is.\n\nAttachments: plan.pdf, Budget.xlsx')
  assert.deepEqual(m.parts!.filter(p => p.picture).map(p => p.picture), [`${hash('M1')}.1/image001.png`])
  const f = s.item(FILE)
  assert.deepEqual([f.title, f.file, f.place], ['plan.pdf', `${hash('M1')}.0/plan.pdf`, 'Inbox / Plan of the pier'])
  assert.equal(s.pictures.get(f.file!)!.toString(), '%PDF-1.4 made up')
  assert.deepEqual([s.text('mail:M3'), s.item('mail:M3').place], ['Blue, please.', 'Inbox / Boats'])
  assert.match(s.text('mail:M2'), /See below\.[\s\S]*Blue, please\./)
  // the inbox and what was sent come first; pictures from elsewhere are never fetched, so nobody learns that a mail was read
  assert.deepEqual([...new Set(a.asks().filter(x => x.endsWith('/messages')).map(x => x.split('/')[2]))], ['F-in', 'F-sent', 'F-old', 'F-boats'])
  assert.ok(a.asked.every(x => x.url.host === 'outlook.office.com' && x.method === 'GET'))

  const e = s.item(`event:${hash('E1')}`)
  assert.deepEqual([e.title, e.kind, e.place, e.author, e.people, e.created], ['Boat check', 'event', 'Calendar', 'Bo Kim', ['Bo Kim', 'Ana Li'], Date.UTC(2026, 2, 2, 9)])
  assert.match(s.text(e.id), /^Monday,? 2 March 2026, \d\d:\d\d to .*\nRepeats every 2 weeks on Monday until 2026-12-31\nWhere: Pier 4\nWith: Bo Kim, Ana Li\nBring the list\.$/)
  assert.match(s.text(`event:${hash('E2')}`), /^Monday,? 1 June 2026$/)
})

test('asks only for what is new, changed or gone', async () => {
  const a = box(), s = new Shelf(), again = async () => { a.asked.length = 0; await s.read(outlookWork, a.fetch, { window: a.window }); return a.asks().filter(x => /\/messages/.test(x)) }
  await again()
  // two folders are looked at each time, and no message is fetched
  assert.deepEqual([await again(), s.put, s.gone], [['/MailFolders/F-in/messages', '/MailFolders/F-sent/messages'], [], []])

  a.put(mail('M5', 'F-old', 1, 'More rope', '<p>And a hook.</p>'))
  a.put(mail('M6', 'F-in', 1, 'Lunch', '<p>At noon?</p>'))
  a.world.events[1] = { ...a.world.events[1]!, Subject: 'Harbour weekend', LastModifiedDateTime: '2026-05-02T00:00:00Z' }
  await again()
  assert.deepEqual(s.put.sort(), ['mail:M5', 'mail:M6', `event:${hash('E2')}`].sort())

  // it was only read: nothing is made again
  const m = a.world.log.find(x => x.id === 'M1')!.mail!
  a.put({ ...m, IsRead: true })
  assert.deepEqual([(await again()).length, s.put, s.same.includes('mail:M1')], [3, [], true])

  // a mail is thrown away, with its attachment, and an event taken out
  a.drop('M1')
  a.world.events.shift()
  await again()
  assert.deepEqual(s.gone.sort(), ['mail:M1', FILE, `event:${hash('E1')}`].sort())

  // Outlook has forgotten the mark: the folder is read again, and nothing doubles
  a.world.forgotten = true
  await again()
  assert.deepEqual([s.put, s.same], [[], ['mail:M6', `event:${hash('E2')}`]])
})

test('keeps to what the user wants, and to how far back', async () => {
  const a = box(), s = new Shelf()
  await s.read(outlookWork, a.fetch, { window: a.window, account: { days: 30, skip: ['Boats'] } })
  assert.deepEqual([...s.items.keys()].filter(k => k.startsWith('mail')).sort(), ['mail:M1', 'mail:M2'])
  assert.ok(!s.items.has(`event:${hash('E2')}`))
  await s.read(outlookWork, a.fetch, { window: a.window, account: { keep: ['Calendar'] } })
  assert.ok(s.put.length === 2 && s.put.every(k => k.startsWith('event:')))
})

test('goes on after it was stopped', async () => {
  const a = box(), s = new Shelf(), stop = new AbortController()
  await s.read(outlookWork, async (url, init) => { if (url.includes('F-sent/messages')) stop.abort(); return a.fetch(url, init) }, { window: a.window, stop: stop.signal })
  assert.deepEqual([s.done, [...s.items.keys()].filter(k => k.startsWith('mail'))], ['part', ['mail:M1']])
  await s.read(outlookWork, a.fetch, { window: a.window })
  assert.ok(!s.put.includes('mail:M1') && ['mail:M2', 'mail:M3', 'mail:M4'].every(k => s.put.includes(k)))
})

test('says so when Microsoft has closed this way, and when the form has changed', async () => {
  const a = box(), s = new Shelf()
  await assert.rejects(s.read(outlookWork, async (url, init) => (url.includes('/messages?') ? Response.json({ value: [{ Id: 'x', Subject: 'secret' }] }) : a.fetch(url, init)), { window: a.window }), /^Error: Outlook answered in a form Crowler does not know \(where mail goes on\)\./)
  a.world.closed = true
  await assert.rejects(s.read(outlookWork, a.fetch, { window: a.window }), /Microsoft has closed the way/)
})

test('reads a personal mailbox with the token its own page has', async () => {
  const a = box(), s = new Shelf()
  a.pages.at['outlook.live.com'] = kept('service::outlook.office.com::MBI_SSL', { tenant: '9188040d-6c67-4c5b-b112-36a304b66dad' })
  await s.read(outlookHome, a.fetch, { window: a.window })
  assert.ok(s.items.has('mail:M1'))
})
