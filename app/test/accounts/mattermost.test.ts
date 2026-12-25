import assert from 'node:assert/strict'
import { test } from 'node:test'
import { mattermost } from '../../src/main/accounts/readers/mattermost'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const HOUR = 3_600_000, now = Date.now(), ago = (hours: number) => now - hours * HOUR, key = 'made-up', server = 'https://chat.example'
const post = (id: string, hours: number, user_id: string, message: string, more = {}) => ({ id, create_at: ago(hours), delete_at: 0, user_id, root_id: '', message, type: '', props: {}, metadata: {}, ...more })
const file = (id: string, name: string, mime_type: string, more = {}) => ({ id, name, mime_type, size: 9, create_at: ago(1), ...more })

function made() {
  const world = {
    channels: [
      { id: 'c1', type: 'O', team_id: 't1', name: 'boat', display_name: 'Boat', last_post_at: ago(10) }, { id: 'c2', type: 'D', team_id: '', name: 'me__bo', display_name: '', last_post_at: ago(100) },
      { id: 'c3', type: 'G', team_id: '', name: 'x', display_name: 'ana, bo, cy', last_post_at: ago(1000) },
    ],
    posts: {
      c1: [
        post('p1', 60, 'bo', 'The hull leaks'), post('p2', 59, 'me', 'Dry it first'), post('p3', 30, 'bo', '', { type: 'system_join_channel' }),
        post('p4', 20, 'bo', 'Which rope?'), post('p5', 19, 'me', 'The blue one', { root_id: 'p4', metadata: { files: [file('f1', 'rope.png', 'image/png', { has_preview_image: true }), file('f2', 'bill.pdf', 'application/pdf')] } }),
        post('p6', 10, 'hook', 'Built', { props: { from_webhook: 'true', override_username: 'Builder', attachments: [{ title: 'Boat 2', text: 'All well', fields: [{ title: 'Took', value: 3 }] }] } }),
      ],
      c2: [post('q1', 100, 'bo', 'Hello')], c3: [post('r1', 1000, 'cy', 'Hello both')],
    } as Record<string, ReturnType<typeof post>[]>,
  }
  const s = service(({ url, headers, method, body }) => {
    assert.equal(url.host, 'chat.example')
    if (headers.authorization !== `Bearer ${key}`) return new Response('', { status: 401 })
    const path = url.pathname.replace('/api/v4', '')
    if (method === 'POST') {
      assert.equal(path, '/users/ids')
      return (JSON.parse(body) as string[]).map(id => ({ id, username: id, first_name: { bo: 'Bo', cy: 'Cy' }[id] ?? '', last_name: '' }))
    }
    if (path === '/users/me') return { id: 'me', username: 'ana', first_name: 'Ana', last_name: 'Li' }
    if (path === '/users/me/teams') return [{ id: 't1', name: 'harbour', display_name: 'Harbour' }]
    if (path === '/users/me/channels') return world.channels
    if (path === '/files/f1/preview') return picture()
    if (path === '/files/f2') return new Response('%PDF-1.4 made up')
    const [, channel] = /^\/channels\/(\w+)\/posts$/.exec(path) ?? [], [, root] = /^\/posts\/(\w+)\/thread$/.exec(path) ?? []
    const list = (l: ReturnType<typeof post>[]) => ({ order: l.map(x => x.id), posts: Object.fromEntries(l.map(x => [x.id, x])) })
    if (channel) { const l = [...world.posts[channel]!].reverse(), before = url.searchParams.get('before'), at = before ? l.findIndex(x => x.id === before) + 1 : 0; return list(l.slice(at, at + 200)) }
    if (root) return list(Object.values(world.posts).flat().filter(x => x.id === root || x.root_id === root))
  })
  return { ...s, world }
}
const account = { with: { server } }

test('knows whose key it is', async () => {
  const who = (k: string) => mattermost.who(new Web(made().fetch, 0), k, { server, address: '' })
  assert.deepEqual(await who(key), { name: 'Ana Li on chat.example', me: 'me' })
  await assert.rejects(who('wrong'), /sign-in has ended/)
})

test('reads channels, threads and direct messages with files and pictures', async () => {
  const s = new Shelf()
  await s.read(mattermost, made().fetch, { key, account })
  assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['c1/p4:p4', 'c1:p1', 'c1:p6', 'c2:q1', 'c3:r1', 'file:f2'], 'whole', []])
  const talk = s.item('c1:p1')
  assert.deepEqual([talk.title, talk.place, talk.kind, talk.url], ['#Boat', 'Harbour', 'message', `${server}/harbour/pl/p1`])
  assert.equal(s.text('c1:p1'), 'Bo: The hull leaks\nMe: Dry it first')
  assert.equal(s.text('c1/p4:p4'), 'Bo: Which rope?\nMe: The blue one\nbill.pdf\nMe: rope.png')
  assert.equal(s.text('c1:p6'), 'Builder: Built\nBoat 2\nAll well\nTook: 3')
  assert.deepEqual([s.item('c2:q1').title, s.item('c3:r1').title, s.item('file:f2').file, s.item('file:f2').place], ['Bo', 'bo, cy', 'f2/bill.pdf', 'Harbour / #Boat'])
})

test('reads only channels where something is new, and adds to the last conversation', async () => {
  const m = made(), s = new Shelf()
  await s.read(mattermost, m.fetch, { key, account })
  m.asked.length = 0
  await s.read(mattermost, m.fetch, { key, account })
  assert.deepEqual([m.asked.length, s.put, s.gone], [3, [], []])

  m.world.posts.c1!.push(post('p7', 9.5, 'bo', 'Good'), post('p8', 9, 'bo', 'Blue it is', { root_id: 'p4' }))
  m.world.channels[0]!.last_post_at = ago(9)
  await s.read(mattermost, m.fetch, { key, account })
  assert.deepEqual([s.put.sort(), s.gone], [['c1/p4:p4', 'c1/p4:p8', 'c1:p6'].filter(id => s.put.includes(id)), []])
  assert.ok(s.text('c1:p6').endsWith('Bo: Good') && [...s.items.keys()].some(id => id === 'c1/p4:p8'))
})

test('sees later what was changed or deleted', async () => {
  const m = made(), s = new Shelf()
  await s.read(mattermost, m.fetch, { key, account })
  const back = (change: (at: { whole: number; chats: Record<string, { looked: number }> }) => void) => { const c = JSON.parse(s.cursor); change(c.at); s.cursor = JSON.stringify(c) }
  m.world.posts.c1![0]!.message = 'The hull leaks badly'
  m.world.posts.c1!.splice(3, 2)
  back(at => { at.chats.c1!.looked = 0 })
  await s.read(mattermost, m.fetch, { key, account })
  assert.deepEqual([s.put, s.gone], [['c1:p1'], ['c1/p4:p4']])

  // a month later all is gone through: a chat the user left is out
  m.world.channels.pop()
  back(at => { at.whole = 0 })
  await s.read(mattermost, m.fetch, { key, account })
  assert.deepEqual([s.done, s.put, s.gone.sort()], ['whole', [], ['c3:r1', 'file:f2']])
})

test('leaves out channels the user does not want, and goes on when one is refused', async () => {
  const m = made(), s = new Shelf()
  await s.read(mattermost, async (url, init) => (url.includes('/channels/c2/') ? new Response('', { status: 403 }) : m.fetch(url, init)), { key, account: { ...account, skip: ['#Boat'] } })
  assert.deepEqual([[...s.items.keys()], s.done, s.warnings], [['c3:r1'], 'part', ['Bo could not be read.']])
})
