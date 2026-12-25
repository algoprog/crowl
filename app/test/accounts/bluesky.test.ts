import assert from 'node:assert/strict'
import { test } from 'node:test'
import { bluesky } from '../../src/main/accounts/readers/bluesky'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const key = 'abcd-1234-efgh-5678', server = 'https://bsky.social', home = 'https://oyster.example', ME = { did: 'did:plc:ana', handle: 'ana.example', displayName: 'Ana Li' }, BO = { did: 'did:plc:bo', handle: 'bo.example', displayName: '' }
const post = (id: string, author: typeof ME, text: string, more = {}) => ({ uri: `at://${author.did}/app.bsky.feed.post/${id}`, cid: `made-up-cid-of-${id}`, author, indexedAt: '2026-01-02T00:00:01.000Z', record: { text, createdAt: '2026-01-02T00:00:00.000Z' } as object, viewer: {}, ...more })
const at = (id: string, who = ME) => `at://${who.did}/app.bsky.feed.post/${id}`

function made() {
  const world = {
    own: [
      post('a1', ME, 'Tar on the hull, see tar.example/ho...', { record: { text: 'Tar on the hull, see tar.example/ho...', createdAt: '2026-01-02T00:00:00.000Z', facets: [{ features: [{ uri: 'https://tar.example/how' }] }, { features: [{ tag: 'boats' }] }] }, embed: { $type: 'app.bsky.embed.images#view', images: [{ thumb: 'https://cdn.example/t', fullsize: 'https://cdn.example/f', alt: 'A hull, half black' }] } }),
      post('a2', ME, 'So true', { embed: { $type: 'app.bsky.embed.recordWithMedia#view', record: { record: { author: BO, value: { text: 'Boats are work' } } }, media: { external: { uri: 'https://rope.example', title: 'Splicing', description: 'Step by step' } } } }),
    ],
    saved: [post('b1', BO, 'How to splice', { viewer: { bookmarked: true } })], likes: [post('b2', BO, '', { viewer: { like: 'at://x' }, embed: { $type: 'app.bsky.embed.video#view', thumbnail: 'https://shut.example/v', alt: 'Low tide' } })], mentions: [post('b3', BO, '@ana.example nice')],
  }
  const s = service(({ url, headers, method, json }) => {
    if (url.pathname === '/xrpc/com.atproto.server.createSession') {
      assert.deepEqual([method, url.host], ['POST', 'bsky.social'])
      return json.password === key && json.identifier === 'ana.example' ? { accessJwt: 'short', refreshJwt: 'long', handle: ME.handle, did: ME.did, didDoc: { service: [{ id: '#atproto_pds', serviceEndpoint: home }] } } : new Response('', { status: 401 })
    }
    assert.equal(method, 'GET')
    if (url.host !== 'oyster.example') { assert.equal(headers.authorization, undefined); return url.host === 'shut.example' ? new Response('', { status: 401 }) : picture() }
    assert.equal(headers.authorization, 'Bearer short')
    const what = url.pathname.split('.').at(-1), q = url.searchParams, from = Number(q.get('cursor') ?? 0), next = (all: object[]) => (from + 1 < all.length ? { cursor: `${from + 1}` } : {})
    if (what === 'getAuthorFeed') { const all = [...world.own.map(post => ({ post })), { post: post('c1', BO, 'Passed on'), reason: {} }]; return { feed: all.slice(from, from + 1), ...next(all) } }
    if (what === 'getActorLikes') return { feed: world.likes.map(post => ({ post })) }
    if (what === 'getBookmarks') return { bookmarks: [...world.saved, { uri: 'at://gone', notFound: true }].map(item => ({ item })) }
    if (what === 'listNotifications') { assert.deepEqual(q.getAll('reasons'), ['mention', 'reply', 'quote']); return { notifications: world.mentions.map(p => ({ uri: p.uri })) } }
    if (what === 'getPosts') return { posts: world.mentions.filter(p => q.getAll('uris').includes(p.uri)) }
  })
  return { ...s, world }
}
const account = { with: { server, address: '@ana.example' } }

test('knows whose key it is, and refuses the password of the account', async () => {
  const who = (k: string) => bluesky.who(new Web(made().fetch, 0), k, { server, address: 'ana.example' })
  assert.deepEqual(await who(key), { name: '@ana.example on Bluesky', me: ME.did })
  await assert.rejects(who('abcd-1234-efgh-0000'), /sign-in has ended/)
  await assert.rejects(who('my real password'), /not an app password/)
})

test('reads posts, saved posts, likes and mentions, with pictures and what is said about them', async () => {
  const s = new Shelf()
  await s.read(bluesky, made().fetch, { key, account })
  assert.deepEqual([[...s.items.keys()], s.done, s.warnings], [[at('a1'), at('a2'), at('b1', BO), at('b2', BO), at('b3', BO)], 'whole', []])
  const i = s.item(at('a1'))
  assert.deepEqual([i.place, i.author, i.url, i.extra, s.pictures.size], ['Bluesky / Your posts', 'Ana Li', `https://bsky.app/profile/${ME.did}/post/a1`, { account: '@ana.example', labels: ['boats'] }, 1])
  assert.equal(s.text(at('a1')), 'Tar on the hull, see tar.example/ho...\nhttps://tar.example/how\nA hull, half black')
  assert.equal(s.text(at('a2')), 'So true\nbo.example: Boats are work\nSplicing\nStep by step\nhttps://rope.example')
  assert.deepEqual([s.item(at('b1', BO)).place, s.item(at('b2', BO)).title, s.item(at('b2', BO)).starred, s.item(at('b3', BO)).place], ['Bluesky / Saved', 'Low tide', true, 'Bluesky / Mentions'])
})

test('asks for the first pages only, and sees a week later what is gone', async () => {
  const m = made(), s = new Shelf()
  await s.read(bluesky, m.fetch, { key, account })
  m.asked.length = 0
  await s.read(bluesky, m.fetch, { key, account })
  assert.deepEqual([m.asked.length, s.put, s.gone], [6, [], []])

  m.world.own.unshift(post('a0', ME, 'Afloat'))
  m.world.likes = []
  await s.read(bluesky, m.fetch, { key, account })
  assert.deepEqual([s.put, s.gone], [[at('a0')], []])
  const c = JSON.parse(s.cursor)
  c.at.whole = 0
  s.cursor = JSON.stringify(c)
  await s.read(bluesky, m.fetch, { key, account })
  assert.deepEqual([s.done, s.put, s.gone], ['whole', [], [at('b2', BO)]])
})

test('leaves out what the user does not want, and goes on when a part is refused', async () => {
  const m = made(), s = new Shelf()
  await s.read(bluesky, async (url, init) => (url.includes('getBookmarks') ? new Response('', { status: 400 }) : m.fetch(url, init)), { key, account: { ...account, skip: ['Your posts'] } })
  assert.deepEqual([[...s.items.keys()], s.done, s.warnings], [[at('b2', BO), at('b3', BO)], 'part', ['Your saved posts could not be read.']])
})
