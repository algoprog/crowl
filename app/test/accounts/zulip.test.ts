import assert from 'node:assert/strict'
import { test } from 'node:test'
import { zulip } from '../../src/main/accounts/readers/zulip'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const HOUR = 3600, now = Math.floor(Date.now() / 1000), key = 'made-up', server = 'https://chat.example', address = 'ana@example.org'
const ANA = { id: 1, full_name: 'Ana Li' }, BO = { id: 2, full_name: 'Bo Kim' }
const said = (id: number, hours: number, by: typeof ANA, content: string, more = {}) => ({ id, sender_id: by.id, sender_full_name: by.full_name, type: 'stream', stream_id: 4, display_recipient: 'boat' as string | typeof ANA[], subject: 'The hull.', timestamp: now - Math.round(hours * HOUR), content, flags: [] as string[], ...more })
const direct = (id: number, hours: number, by: typeof ANA, content: string) => said(id, hours, by, content, { type: 'private', stream_id: undefined, display_recipient: [ANA, BO], subject: '' })

function made() {
  const world = {
    said: [
      said(10, 100, BO, 'It leaks, @**Ana Li**, see #**boat>Tar@5**'), said(11, 99, ANA, 'Look: [bow.png](/user_uploads/2/ab/bow.png) and [the plan](/user_uploads/2/cd/plan.pdf)', { flags: ['read', 'starred'] }),
      direct(12, 98, BO, 'Hello'), said(13, 50, BO, 'Rope?', { subject: 'Rope' }), said(14, 20, ANA, 'Dry now'),
    ],
    page: 3,
  }
  const s = service(({ url, headers, method }) => {
    assert.deepEqual([method, url.host], ['GET', 'chat.example'])
    if (url.pathname === '/api/v1/server_settings') return { realm_name: 'Harbour' }
    if (headers.authorization !== `Basic ${Buffer.from(`${address}:${key}`).toString('base64')}`) return new Response('', { status: 401 })
    if (url.pathname === '/api/v1/users/me') return { user_id: 1, full_name: 'Ana Li' }
    if (url.pathname.endsWith('/bow.png')) return picture()
    if (url.pathname.endsWith('/plan.pdf')) return new Response('%PDF-1.4 made up')
    if (url.pathname === '/api/v1/messages') {
      const q = url.searchParams, anchor = q.get('anchor')!, from = anchor === 'oldest' ? 0 : Number(anchor)
      if (anchor === 'date') return Response.json({ msg: 'Invalid anchor' }, { status: 400 })
      const all = world.said.filter(m => m.id >= from), page = all.slice(0, Math.min(Number(q.get('num_after')) + 1, world.page))
      return { messages: page, found_newest: page.length === all.length }
    }
  })
  return { ...s, world }
}
const account = { with: { server, address, place: 'Harbour' } }
const back = (s: Shelf, more: object) => { const c = JSON.parse(s.cursor); Object.assign(c.at, more); s.cursor = JSON.stringify(c) }

test('knows whose key it is', async () => {
  const who = (k: string) => zulip.who(new Web(made().fetch, 0), k, { server, address })
  assert.deepEqual(await who(key), { name: 'Ana Li on Harbour', me: '1', with: { place: 'Harbour' } })
  await assert.rejects(who('wrong'), /sign-in has ended/)
})

test('reads topics and direct messages with files and pictures, over several pages', async () => {
  const s = new Shelf()
  await s.read(zulip, made().fetch, { key, account })
  const ids = [...s.items.keys()], hull = ids.find(i => i.endsWith(':10'))!, files = ids.filter(i => i.startsWith('file:'))
  assert.deepEqual([ids.length, files.length, s.warnings], [5, 1, []])
  const i = s.item(hull)
  assert.deepEqual([i.title, i.place, i.starred, i.url], ['#boat > The hull.', 'Harbour', true, `${server}/#narrow/channel/4/topic/The.20hull.2E/near/10`])
  assert.equal(s.text(hull), 'Bo Kim: It leaks, @Ana Li, see #boat > Tar\nMe: Look: bow.png and the plan\nMe: bow.png')
  assert.deepEqual([s.item('dm/1-2:12').title, s.item('dm/1-2:12').url, s.item(files[0]!).title], ['Bo Kim', `${server}/#narrow/dm/1,2-dm/near/12`, 'the plan'])
})

test('asks little when nothing is new, and adds to the last conversation of a topic', async () => {
  const m = made(), s = new Shelf()
  await s.read(zulip, m.fetch, { key, account })
  m.asked.length = 0
  await s.read(zulip, m.fetch, { key, account })
  assert.deepEqual([m.asked.length, s.put, s.gone], [2, [], []])

  m.world.said.push(said(15, 18, BO, 'Paint it'), said(16, 1, BO, 'Done?'), direct(17, 0.5, BO, 'Lunch'))
  await s.read(zulip, m.fetch, { key, account })
  assert.deepEqual([s.put.map(i => i.split(':')[1]).sort(), s.gone], [['14', '16', '17'], []])
  assert.equal(s.text(s.put.find(i => i.endsWith(':14'))!), 'Me: Dry now\nBo Kim: Paint it')
})

test('sees later what was changed, moved to another topic or deleted', async () => {
  const m = made(), s = new Shelf()
  await s.read(zulip, m.fetch, { key, account })
  m.world.said[0]!.content = 'It leaks badly'
  m.world.said.splice(2, 1)
  m.world.said[2]!.subject = 'Cordage'
  back(s, { looked: 0 })
  await s.read(zulip, m.fetch, { key, account })
  assert.deepEqual([[...new Set(s.put)].map(i => i.split(':')[1]).sort(), s.gone.map(i => i.split(':')[1]).sort()], [['10', '13'], ['12', '13']])
  assert.ok([...s.items.values()].some(i => i.title === '#boat > Cordage'))

  m.world.said.shift()
  back(s, { whole: 0 })
  await s.read(zulip, m.fetch, { key, account })
  assert.deepEqual([s.done, s.put.map(i => i.split(':')[1]), s.gone.filter(i => i.endsWith(':10')).length > 0], ['whole', ['11'], true])
})

test('leaves out channels the user does not want, and what is too old', async () => {
  const s = new Shelf()
  await s.read(zulip, made().fetch, { key, account: { ...account, skip: ['boat'] } })
  assert.deepEqual([...s.items.keys()], ['dm/1-2:12'])
  const late = new Shelf()
  await late.read(zulip, made().fetch, { key, account: { ...account, days: 1 } })
  assert.deepEqual([...late.items.keys()].map(i => i.split(':')[1]), ['14'])
})
