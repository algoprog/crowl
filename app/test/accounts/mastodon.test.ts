import assert from 'node:assert/strict'
import { test } from 'node:test'
import { mastodon } from '../../src/main/accounts/readers/mastodon'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const key = 'made-up', server = 'https://social.example', ME = { id: '1', username: 'ana', acct: 'ana', display_name: 'Ana Li :boat:' }, BO = { id: '2', username: 'bo', acct: 'bo@other.example', display_name: '' }
const status = (id: string, account: typeof ME, content: string, more = {}) => ({ id, uri: `${server}/s/${id}`, url: `${server}/@x/${id}`, created_at: '2026-01-02T00:00:00.000Z', edited_at: null, account, content, visibility: 'public', spoiler_text: '', media_attachments: [] as object[], mentions: [] as object[], tags: [] as object[], card: null, favourited: false, bookmarked: false, ...more })
const shown = (id: string, url: string, description: string | null) => ({ id, type: 'image', url, preview_url: null, description })

function made() {
  const world = {
    own: [status('9', ME, '<p>Tar on the hull</p><p>It <a href="https://tar.example/how"><span class="invisible">https://</span><span class="">tar.example/how</span></a></p>', { media_attachments: [shown('m1', 'https://files.example/hull.jpg', 'A hull, half black')], tags: [{ name: 'boats' }] }), status('8', ME, '', { media_attachments: [shown('m2', 'https://files.example/rope.jpg', 'Blue rope')] })],
    bookmarks: [status('7', BO, '<p>How to splice</p>', { bookmarked: true, card: { url: 'https://rope.example', title: 'Splicing', description: 'Step by step' }, media_attachments: [shown('m3', 'https://shut.example/x.jpg', null)] })],
    favourites: [status('6', BO, '<p>Low tide</p>', { favourited: true, poll: { options: [{ title: 'Yes' }, { title: 'No' }] } })],
    mentions: [status('5', BO, '<p><span class="h-card">@<span>ana</span></span> nice</p>', { visibility: 'direct', mentions: [{ id: '1', acct: 'ana' }] })],
  }
  const s = service(({ url, headers, method }) => {
    assert.equal(method, 'GET')
    if (url.host !== 'social.example') { assert.equal(headers.authorization, undefined); return url.host === 'shut.example' ? new Response('', { status: 401 }) : picture() }
    if (headers.authorization !== `Bearer ${key}`) return new Response('', { status: 401 })
    const path = url.pathname.replace('/api/v1/', '')
    const page = (all: object[]) => {
      const from = Number(url.searchParams.get('max_id') ?? 0), next = from + 1 < all.length ? { link: `<${url.origin}${url.pathname}?max_id=${from + 1}>; rel="next", <${url.origin}${url.pathname}?min_id=1>; rel="prev"` } : undefined
      return Response.json(all.slice(from, from + 1), { headers: next ?? {} })
    }
    if (path === 'accounts/verify_credentials') return ME
    if (path === 'accounts/1/statuses') return page(world.own)
    if (path === 'bookmarks') return page(world.bookmarks)
    if (path === 'favourites') return page(world.favourites)
    if (path === 'notifications') return page(world.mentions.map(status => ({ type: 'mention', status })))
  })
  return { ...s, world }
}
const account = { with: { server } }

test('knows whose key it is', async () => {
  const who = (k: string) => mastodon.who(new Web(made().fetch, 0), k, { server, address: '' })
  assert.deepEqual(await who(key), { name: '@ana@social.example', me: '1' })
  await assert.rejects(who('wrong'), /sign-in has ended/)
})

test('reads posts, bookmarks, favourites and mentions, with pictures and what is said about them', async () => {
  const s = new Shelf()
  await s.read(mastodon, made().fetch, { key, account })
  assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['5', '6', '7', '8', '9'], 'whole', []])
  const i = s.item('9')
  assert.deepEqual([i.title, i.place, i.author, i.kind, i.starred], ['Tar on the hull', 'social.example / Your posts', 'Ana Li', 'post', false])
  assert.equal(s.text('9'), 'Tar on the hull\nIt https://tar.example/how\nA hull, half black')
  assert.deepEqual([s.item('8').title, [...s.pictures.keys()].sort()], ['Blue rope', ['m1.jpg', 'm2.jpg']])
  assert.deepEqual([s.item('7').place, s.text('7'), s.item('7').starred], ['social.example / Bookmarks', 'How to splice\nSplicing\nStep by step\nhttps://rope.example', true])
  assert.deepEqual([s.text('6'), s.item('5').place, s.item('5').extra], ['Low tide\n- Yes\n- No', 'social.example / Mentions', { account: '@bo@other.example', private: true }])
})

test('asks for the first pages only, and sees a week later what is gone', async () => {
  const m = made(), s = new Shelf()
  await s.read(mastodon, m.fetch, { key, account })
  m.asked.length = 0
  await s.read(mastodon, m.fetch, { key, account })
  assert.deepEqual([m.asked.length, s.put, s.gone], [5, [], []])

  m.world.own.unshift(status('10', ME, '<p>Afloat</p>'))
  m.world.bookmarks = []
  await s.read(mastodon, m.fetch, { key, account })
  assert.deepEqual([s.put, s.gone], [['10'], []])
  const c = JSON.parse(s.cursor)
  c.at.whole = 0
  s.cursor = JSON.stringify(c)
  await s.read(mastodon, m.fetch, { key, account })
  assert.deepEqual([s.done, s.put, s.gone], ['whole', [], ['7']])
})

test('leaves out what the user does not want, and goes on when a part is refused', async () => {
  const m = made(), s = new Shelf()
  await s.read(mastodon, async (url, init) => (url.includes('/favourites') ? new Response('', { status: 403 }) : m.fetch(url, init)), { key, account: { ...account, skip: ['Your posts'] } })
  assert.deepEqual([[...s.items.keys()], s.done, s.warnings], [['7', '5'], 'part', ['Your favourites could not be read.']])
})
