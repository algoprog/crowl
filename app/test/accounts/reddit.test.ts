import assert from 'node:assert/strict'
import { test } from 'node:test'
import { reddit } from '../../src/main/accounts/readers/reddit'
import { Web } from '../../src/main/accounts/web'
import { type Asked, Shelf, picture, service } from './kit'
import { guard, page } from './worlds/page'

const T = Date.parse('2026-05-04T10:00:00Z') / 1000
const post = (id: string, more: object = {}) => ({ kind: 't3', data: { name: `t3_${id}`, author: 'ana', title: `About ${id}`, selftext: '', is_self: true, subreddit: 'boats', subreddit_name_prefixed: 'r/boats', permalink: `/r/boats/comments/${id}/about/`, created_utc: T, saved: false, url: `https://www.reddit.com/r/boats/comments/${id}/about/`, ...more } })
const comment = (id: string, body: string, more: object = {}) => ({ kind: 't1', data: { name: `t1_${id}`, author: 'me', body, link_title: 'Which rope?', subreddit: 'boats', subreddit_name_prefixed: 'r/boats', permalink: `/r/boats/comments/q/which/${id}/`, created_utc: T, saved: false, ...more } })
type Thing = ReturnType<typeof post> | ReturnType<typeof comment>

function world() {
  const o = {
    name: 'me' as string | null, guarded: false, odd: '', refused: '',
    lists: {
      saved: [post('pier', { saved: true, selftext: 'Our pier & its planks', link_flair_text: 'Help' }), comment('c9', 'Use nylon', { author: 'bo', saved: true })],
      submitted: [
        post('own', { author: 'me', is_self: false, url_overridden_by_dest: 'https://ropes.example/nylon', preview: { images: [{ source: { url: 'https://preview.redd.it/big.jpg?s=1' }, resolutions: [{ url: 'https://preview.redd.it/small.jpg?s=1' }, { url: 'https://preview.redd.it/fine.jpg?s=1' }] }] } }),
        post('many', { author: 'me', is_self: false, url_overridden_by_dest: 'https://www.reddit.com/gallery/many', gallery_data: { items: [{ media_id: 'a', caption: 'The bow' }, { media_id: 'b' }] }, media_metadata: { a: { p: [{ u: 'https://preview.redd.it/a.jpg?s=1' }], s: { u: 'https://preview.redd.it/a-big.jpg' } }, b: { p: [{ u: 'https://strange.example/b.jpg' }] } } }),
        post('passed', { author: 'me', is_self: false, crosspost_parent_list: [{ selftext: 'What was said there', subreddit_name_prefixed: 'r/ropes' }] }),
      ],
      comments: [comment('c1', 'I think so too')], upvoted: [post('pier', { saved: true, selftext: 'Our pier & its planks', link_flair_text: 'Help' })],
    } as Record<string, Thing[]>,
  }
  const s = service((a: Asked) => {
    const p = a.url.pathname, q = a.url.searchParams
    if (a.url.host.endsWith('.redd.it')) return picture()
    if (o.guarded) return guard()
    if (p === '/api/me.json') return { kind: 't2', data: o.name ? { name: o.name, id: 'abc' } : { features: {} } }
    const what = /^\/user\/me\/(\w+)\.json$/.exec(p)?.[1] ?? ''
    if (o.refused === what) return new Response('{}', { status: 403 })
    if (o.odd === what) return { data: 'something new' }
    const all = o.lists[what], from = all ? all.findIndex(t => t.data.name === q.get('after')) + 1 : 0
    return all && { kind: 'Listing', data: { children: all.slice(from, from + 100), after: all.length > from + 100 ? all[from + 99]!.data.name : null } }
  })
  const inside = page('https://www.reddit.com', s.fetch), shelf = new Shelf()
  const read = async (more: object = {}) => { s.asked.length = 0; await shelf.read(reddit, s.fetch, { window: inside.window, ...more }); return s.asked.map(a => a.url.pathname.split('/').at(-1)) }
  return Object.assign(o, s, { inside, shelf, read, later() { const c = JSON.parse(shelf.cursor); c.at.looked = 1; shelf.cursor = JSON.stringify(c) } })
}

test('knows who is signed in, and when nobody is', async () => {
  const w = world(), who = () => reddit.who(new Web(w.fetch, 0, undefined, w.inside.window), '', { server: '', address: '' })
  assert.deepEqual(await who(), { name: 'u/me', me: 'abc' })
  w.name = null
  assert.equal(await who(), null)
  await assert.rejects(w.read(), /sign-in has ended/)
})

test('reads what was saved, written and upvoted, with links and pictures', async () => {
  const w = world(), s = w.shelf
  await w.read()
  assert.deepEqual([s.warnings, [...s.items.keys()]], [[], ['t3_pier', 't1_c9', 't3_own', 't3_many', 't3_passed', 't1_c1']])
  const p = s.item('t3_pier'), c = s.item('t1_c9')
  assert.deepEqual([p.kind, p.title, p.place, p.author, p.starred, p.url, s.text('t3_pier')], ['post', 'About pier', 'r/boats', 'u/ana', true, 'https://www.reddit.com/r/boats/comments/pier/about/', 'Our pier & its planks\n\nFlair: Help'])
  assert.deepEqual([c.title, c.author, c.starred, s.text('t1_c9')], ['Which rope?', 'u/bo', true, 'Use nylon'])
  assert.deepEqual([s.text('t3_own'), s.text('t3_many'), s.text('t3_passed')], ['https://ropes.example/nylon', 'The bow', 'What was said there'])
  // only pictures that Reddit keeps, in the size it shows
  assert.deepEqual(w.asked.map(a => a.url).filter(u => u.host !== 'www.reddit.com').map(u => u.host + u.pathname), ['preview.redd.it/fine.jpg', 'preview.redd.it/a.jpg'])
  assert.ok(w.asked.every(a => a.method === 'GET'))
  assert.deepEqual([...new Set(w.inside.opened)], ['https://www.reddit.com/robots.txt'])
})

test('asks only for what is new, and takes out what is no longer in a list', async () => {
  const w = world(), s = w.shelf
  w.lists.saved!.push(...Array.from({ length: 250 }, (_, n) => post(`s${n}`, { saved: true })))
  await w.read()
  assert.equal(s.items.size, 256)
  w.lists.saved!.unshift(post('new', { saved: true }))
  assert.deepEqual([await w.read(), s.put], [['me.json', 'saved.json', 'submitted.json', 'comments.json', 'upvoted.json'], ['t3_new']])
  // no longer saved. One of them is still among the upvoted.
  w.lists.saved = w.lists.saved!.filter(t => !['t3_pier', 't3_s200'].includes(t.data.name))
  w.lists.upvoted![0]!.data.saved = false
  w.later()
  await w.read()
  assert.deepEqual([s.gone, s.item('t3_pier').starred], [['t3_s200'], false])
})

test('keeps what only fell off the end of a full list', async () => {
  const w = world(), s = w.shelf
  w.lists = { saved: Array.from({ length: 1000 }, (_, n) => post(`s${n}`, { saved: true })), submitted: [], comments: [], upvoted: [] }
  await w.read()
  w.lists.saved = [post('new', { saved: true }), ...w.lists.saved!.filter(t => t.data.name !== 't3_s5').slice(0, 990)]
  w.later()
  await w.read()
  assert.deepEqual([s.gone, s.items.size], [['t3_s5'], 1000])
})

test('says which list went wrong, and nothing of what was there', async () => {
  const w = world()
  w.odd = 'comments'; w.refused = 'upvoted'
  await w.read()
  assert.deepEqual([w.shelf.warnings, w.shelf.items.size], [['What Reddit lists as “comments” could not be read. Reddit answered in a form Crowler does not know (comments). It may have changed: a newer version of Crowler may help.'], 5])
  w.guarded = true
  await assert.rejects(w.read(), /Reddit first wants to see that a person is there/)
})
