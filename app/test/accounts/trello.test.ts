import assert from 'node:assert/strict'
import { test } from 'node:test'
import { trello } from '../../src/main/accounts/readers/trello'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const APP = 'a'.repeat(32), OWN = `ATTA${'b'.repeat(64)}`, mine = { key: OWN, account: { with: { address: APP } } }
const HULL = '5f000000aaaaaaaaaaaaaaaa', ROPE = '60000000aaaaaaaaaaaaaaaa'
const card = (id: string, name: string, dateLastActivity: string, more = {}) => ({ id, name, desc: '', shortUrl: `https://trello.com/c/${id}`, closed: false, idList: 'l1', dateLastActivity, due: null as string | null, dueComplete: false, labels: [] as object[], members: [] as object[], checklists: [] as object[], attachments: [] as object[], actions: [] as object[], ...more })

function made() {
  const world = {
    boards: [{ id: 'b1', name: 'Boat', desc: 'All about it', url: 'https://trello.com/b/b1', closed: false, dateLastActivity: '2026-01-05T00:00:00.000Z', organization: { displayName: 'Harbour' }, lists: [{ id: 'l1', name: 'Doing' }] }, { id: 'b2', name: 'Old', desc: '', url: 'https://trello.com/b/b2', closed: true, dateLastActivity: null, organization: null, lists: [] }],
    cards: { b1: [
      card(ROPE, 'Buy rope', '2026-01-04T00:00:00.000Z', { closed: true }),
      card(HULL, 'Mend the hull', '2026-01-05T00:00:00.000Z', {
        desc: 'It **leaks**.', due: '2026-02-01T12:00:00.000Z', labels: [{ name: 'urgent', color: 'red' }, { name: '', color: 'blue' }], members: [{ fullName: 'Ana Li' }], checklists: [{ name: 'Steps', checkItems: [{ name: 'Tar', state: 'incomplete', pos: 2 }, { name: 'Dry it', state: 'complete', pos: 1 }] }],
        actions: [{ id: 'x1', date: '2026-01-05T00:00:00.000Z', data: { text: 'Done soon' }, memberCreator: { fullName: 'Bo Kim' } }],
        attachments: [
          { id: 'f1', name: 'The bow', fileName: 'bow.png', url: 'https://trello.com/1/cards/x/attachments/f1/download/bow.png', isUpload: true, mimeType: 'image/png', bytes: 9, date: '2026-01-04T00:00:00.000Z', previews: [{ url: 'https://trello.com/1/cards/x/attachments/f1/previews/p/download/bow.png', width: 600 }, { url: 'https://trello.com/huge.png', width: 4000 }] },
          { id: 'f2', name: 'plan.pdf', url: 'https://trello.com/1/cards/x/attachments/f2/download/plan.pdf', isUpload: true, mimeType: 'application/pdf', bytes: 9, date: '2026-01-04T00:00:00.000Z' },
          { id: 'f3', name: 'Tides', url: 'https://tides.example/', isUpload: false, mimeType: null, bytes: null, date: '2026-01-04T00:00:00.000Z' },
        ],
      }),
    ], b2: [] } as Record<string, ReturnType<typeof card>[]>,
    deleted: [] as string[],
  }
  const s = service(({ url, headers, method }) => {
    assert.equal(method, 'GET')
    assert.ok(/^(api\.)?trello\.com$/.test(url.host) && !url.href.includes(OWN))
    if (headers.authorization !== `OAuth oauth_consumer_key="${APP}", oauth_token="${OWN}"`) return new Response('invalid token', { status: 401 })
    if (url.host === 'trello.com') { assert.ok(!url.pathname.includes('huge')); return url.pathname.endsWith('png') ? picture() : new Response('%PDF-1.4 made up') }
    if (url.pathname === '/1/members/me') return { id: 'u1', fullName: 'Ana Li', username: 'ana' }
    if (url.pathname === '/1/members/me/boards') return world.boards
    const [, b, what] = /^\/1\/boards\/(\w+)\/(cards\/all|actions)$/.exec(url.pathname) ?? []
    if (what === 'actions') return world.deleted.map(id => ({ data: { card: { id } } }))
    if (what) return world.cards[b!]!.map(({ id, dateLastActivity }) => ({ id, dateLastActivity }))
    return Object.values(world.cards).flat().find(x => url.pathname === `/1/cards/${x.id}`)
  })
  return { ...s, world }
}

test('knows whose keys they are, and says when one is missing', async () => {
  const who = (address: string, k: string) => trello.who(new Web(made().fetch, 0), k, { server: '', address })
  assert.deepEqual(await who(`${APP}\n`, OWN), { name: 'Ana Li on Trello', me: 'u1' })
  // each in the field of the other
  assert.deepEqual(await who(OWN, APP), { name: 'Ana Li on Trello', me: 'u1' })
  await assert.rejects(who(APP, APP), /One of the two is not right/)
  await assert.rejects(who(APP, 'c'.repeat(68)), /sign-in has ended/)
})

test('reads boards and cards with lists, comments, pictures and documents', async () => {
  const m = made(), s = new Shelf()
  await s.read(trello, m.fetch, mine)
  assert.deepEqual([[...s.items.keys()].sort(), s.done], [[HULL, ROPE, 'board:b1', 'board:b2', 'file:f2'].sort(), 'whole'])
  const i = s.item(HULL)
  assert.deepEqual([i.title, i.place, i.kind, i.people, i.created], ['Mend the hull', 'Harbour / Boat', 'task', ['Ana Li', 'Bo Kim'], 0x5f000000 * 1000])
  assert.deepEqual(i.extra, { status: 'Doing', list: 'Doing', labels: ['urgent', 'blue'], due: '2026-02-01T12:00:00.000Z' })
  assert.equal(s.text(HULL), 'It **leaks**.\nSteps\n- [x] Dry it\n- [ ] Tar\nTides: https://tides.example/\nBo Kim: Done soon\nThe bow')
  assert.ok(s.pictures.has('f1/bow.png'))
  assert.deepEqual([s.item('file:f2').file, s.item(ROPE).extra?.status], ['f2/plan.pdf', 'archived'])
})

test('asks once when nothing moved, then only for the card that did', async () => {
  const m = made(), s = new Shelf()
  await s.read(trello, m.fetch, mine)
  m.asked.length = 0
  await s.read(trello, m.fetch, mine)
  assert.deepEqual([m.asked.length, s.put, s.gone], [1, [], []])

  // a week later all is gone through: a document of a card that did not change is still there
  const c = JSON.parse(s.cursor)
  c.at.whole = 0
  s.cursor = JSON.stringify(c)
  await s.read(trello, m.fetch, mine)
  assert.deepEqual([s.done, s.put, s.gone], ['whole', [], []])

  m.world.boards[0]!.dateLastActivity = '2026-01-09T00:00:00.000Z'
  Object.assign(m.world.cards.b1![0]!, { name: 'Buy thick rope', dateLastActivity: '2026-01-09T00:00:00.000Z' })
  m.world.cards.b1!.pop()
  m.world.deleted = [HULL]
  m.asked.length = 0
  await s.read(trello, m.fetch, mine)
  assert.deepEqual([s.put, s.gone, m.asked.length], [[ROPE], [HULL, 'file:f2'], 4])
})

test('leaves out boards the user does not want, and goes on when one is refused', async () => {
  const m = made(), s = new Shelf()
  await s.read(trello, m.fetch, { ...mine, account: { ...mine.account, skip: ['Boat'] } })
  assert.deepEqual([...s.items.keys()], ['board:b2'])
  const again = new Shelf()
  await again.read(trello, async (url, init) => (url.includes('/boards/b1/') ? new Response('', { status: 403 }) : m.fetch(url, init)), mine)
  assert.deepEqual([again.done, again.warnings], ['part', ['Boat could not be read.']])
})
