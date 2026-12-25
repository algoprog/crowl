import assert from 'node:assert/strict'
import { test } from 'node:test'
import { nextcloud } from '../../src/main/accounts/readers/nextcloud'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const key = 'made-up', address = 'ana', server = 'https://cloud.example', T = Date.parse('2026-01-05T00:00:00Z') / 1000
const ana = { uid: 'ana', displayname: 'Ana' }, bo = { uid: 'bo', displayname: 'Bo' }
const note = (id: number, title: string, category = '', more = {}) => ({ id, etag: `e${id}`, readonly: false, title, content: `# ${title}\nWords`, category, favorite: false, modified: T, ...more })
const card = (id: number, title: string, more = {}) => ({ id, title, description: '', lastModified: T, createdAt: T, archived: false, done: null, duedate: null, deletedAt: 0, owner: ana, labels: [], assignedUsers: [], attachmentCount: 0, commentsCount: 0, ...more })

function made() {
  const world = {
    notes: [note(1, 'Tides', 'Sea', { favorite: true, content: 'High at noon\n![Moon](.attachments.1/full%20moon.png)' }), note(2, 'Rope'), note(3, 'Pay', 'Money')],
    boards: [{ id: 7, title: 'Boat', archived: false, deletedAt: 0, ETag: 'm1', lastModified: T }, { id: 8, title: 'Old', archived: false, deletedAt: T, ETag: 'm1', lastModified: T }],
    cards: [card(11, 'Mend hull', { description: '**Sand** it', assignedUsers: [{ participant: bo }], labels: [{ title: 'wood' }], duedate: '2026-02-01T10:00:00+00:00', attachmentCount: 1, commentsCount: 2 }), card(12, 'Buy tar')],
    noDeck: false, noApps: false,
  }
  const s = service(({ url, headers, method }) => {
    assert.equal(method, 'GET')
    assert.equal(url.origin, server)
    assert.equal(headers['ocs-apirequest'], 'true')
    if (headers.authorization !== `Basic ${Buffer.from(`${address}:${key}`).toString('base64')}`) return new Response('{}', { status: 401 })
    const q = url.searchParams, path = url.pathname.replace('/index.php/apps', '')
    if (path === '/ocs/v2.php/cloud/user') return { ocs: { data: { id: 'ana', displayname: 'Ana' } } }
    if (world.noApps) return
    if (path === '/notes/api/v1/notes') {
      const n = Number(q.get('chunkCursor') ?? 0), last = Number(q.get('pruneBefore') ?? 0)
      const l = world.notes.map(x => (x.modified < last ? { id: x.id } : x)).slice(n, n + 2)
      return Response.json(l, { headers: world.notes.length > n + 2 ? { 'x-notes-chunk-cursor': `${n + 2}` } : {} })
    }
    if (path === '/notes/api/v1.4/attachment/1') { assert.equal(q.get('path'), '.attachments.1/full moon.png'); return picture() }
    if (world.noDeck) return new Response('{}', { status: 403 })
    if (path === '/deck/api/v1.1/boards') return world.boards
    if (path === '/deck/api/v1.1/boards/7/stacks') return [{ id: 1, title: 'To do', deletedAt: 0, cards: world.cards }, { id: 2, title: 'Empty', deletedAt: 0 }]
    if (path === '/deck/api/v1.1/boards/7/stacks/archived') return [{ id: 1, title: 'To do', deletedAt: 0, cards: [card(13, 'Paint', { archived: true })] }]
    if (path === '/ocs/v2.php/apps/deck/api/v1.0/cards/11/comments') return { ocs: { data: [{ message: 'Yes', actorDisplayName: 'Ana', creationDateTime: '2026-01-04T00:00:00+00:00' }, { message: 'Oak?', actorDisplayName: 'Bo', creationDateTime: '2026-01-03T00:00:00+00:00' }] } }
    if (path === '/deck/api/v1.1/boards/7/stacks/1/cards/11/attachments') return [{ id: 6, type: 'file', data: 'plan.pdf', createdAt: T, createdBy: 'ana', deletedAt: 0, extendedData: { filesize: 9 } }]
    if (path === '/deck/api/v1.1/boards/7/stacks/1/cards/11/attachments/file/6') return new Response('%PDF made up')
  })
  return { ...s, world }
}
const read = (s: Shelf, m: ReturnType<typeof made>, more = {}) => s.read(nextcloud, m.fetch, { key, account: { with: { server, address }, ...more } })

test('knows who signed in', async () => {
  const who = (k: string) => nextcloud.who(new Web(made().fetch, 0), k, { server, address })
  assert.deepEqual(await who(key), { name: 'Ana on cloud.example', me: 'ana' })
  await assert.rejects(who('wrong'))
})

test('reads notes with their pictures, and cards with comments and files', async () => {
  const s = new Shelf()
  await read(s, made())
  assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['card:11', 'card:12', 'card:13', 'file:file-6', 'note:1', 'note:2', 'note:3'], 'whole', []])
  assert.deepEqual([s.item('note:1').place, s.item('note:1').starred, s.item('note:1').parts!.length, s.item('note:2').place], ['Notes / Sea', true, 2, 'Notes'])
  const i = s.item('card:11')
  assert.deepEqual([s.text('card:11'), i.place, i.people, i.extra], ['**Sand** it\nBo: Oak?\nAna: Yes', 'Deck / Boat', ['Ana', 'Bo'], { status: 'To do', assignee: 'Bo', labels: ['wood'], due: '2026-02-01' }])
  assert.deepEqual([s.item('card:13').extra, s.item('card:12').parts], [{ status: 'archived' }, [{ text: 'Buy tar' }]])
})

test('asks only for what changed, and sees at once what is gone', async () => {
  const m = made(), s = new Shelf()
  await read(s, m)
  m.asked.length = 0
  await read(s, m)
  assert.deepEqual([m.asked.length, s.put, s.gone, s.items.size, s.done], [3, [], [], 7, 'whole'])

  m.world.notes[1] = note(2, 'Old rope', '', { modified: Math.floor(Date.now() / 1000) })
  m.world.notes.pop()
  m.world.boards[0]!.ETag = 'm2'
  m.world.cards = [card(12, 'Buy more tar', { lastModified: T + 9 })]
  await read(s, m)
  assert.deepEqual([s.put.sort(), [...s.items.keys()].sort()], [['card:12', 'note:2'], ['card:12', 'card:13', 'note:1', 'note:2']])
})

test('leaves out what the user does not want, and works without the two apps', async () => {
  const m = made(), s = new Shelf()
  m.world.noDeck = true
  await read(s, m, { skip: ['Money'] })
  assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['note:1', 'note:2'], 'part', ['Deck could not be read.']])
  m.world.noApps = true
  const o = new Shelf()
  await read(o, m)
  assert.deepEqual([o.items.size, o.done, o.warnings], [0, 'whole', []])
})
