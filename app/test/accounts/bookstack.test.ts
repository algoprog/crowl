import assert from 'node:assert/strict'
import { test } from 'node:test'
import { bookstack } from '../../src/main/accounts/readers/bookstack'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const key = 'made-secret', address = 'made-id', server = 'https://wiki.example', ana = { id: 1, name: 'Ana' }, bo = { id: 2, name: 'Bo' }
const page = (id: number, name: string, more = {}) => ({ id, book_id: 1, chapter_id: null as number | null, name, slug: `p${id}`, draft: false, template: false, book_slug: 'boats', html: `<p>${name} text</p>`, created_at: '2026-01-01T00:00:00.000000Z', updated_at: `2026-01-0${id}T00:00:00.000000Z`, created_by: ana, updated_by: ana, tags: [] as object[], comments: { active: [] as object[], archived: [] }, ...more })
const book = (id: number, name: string, slug: string) => ({ id, name, slug, description: `All of ${name}`, created_at: '2026-01-01T00:00:00.000000Z', updated_at: '2026-01-01T00:00:00.000000Z' })
const says = (html: string, created_by: object, children: object[] = []) => ({ comment: { html, created_by, created_at: '2026-01-07T00:00:00.000000Z' }, depth: 0, children })

function made() {
  const world = {
    pages: [
      page(5, 'Hulls', { chapter_id: 9, tags: [{ name: 'Season', value: 'spring' }, { name: 'wood', value: '' }], comments: { active: [says('<p>Longer?</p>', bo, [says('<p>Yes</p>', ana)])], archived: [] }, html: `<h1>Hulls</h1><p>Sand &amp; paint</p><img src="${server}/uploads/images/gallery/a.png" alt="A hull"><img src="${server}/uploads/images/gallery/kept.png"><img src="https://elsewhere.example/x.png">` }),
      page(4, 'Ropes'), page(3, 'Pay', { book_id: 2 }), page(2, 'Form', { template: true }),
    ],
    comments: [] as object[], noPages: false,
    files: [{ id: 3, name: 'Prices', extension: 'pdf', uploaded_to: 5, external: false }, { id: 4, name: 'Shop', extension: '', uploaded_to: 5, external: true }].map(f => ({ ...f, created_at: '2026-01-01T00:00:00.000000Z', updated_at: '2026-01-06T00:00:00.000000Z' })),
  }
  const s = service(({ url, headers, method }) => {
    assert.equal(method, 'GET')
    assert.equal(url.origin, server)
    if (url.pathname === '/uploads/images/gallery/a.png') return picture()
    // behind the sign-in: a page to sign in instead of the picture
    if (url.pathname === '/uploads/images/gallery/kept.png') return new Response('<html>Log in</html>')
    if (headers.authorization !== 'Token made-id:made-secret') return new Response('{}', { status: 401 })
    const q = url.searchParams, path = url.pathname.replace('/api/', ''), all = (data: object[]) => ({ data, total: data.length })
    if (path === 'image-gallery/url/data') { assert.equal(q.get('url'), `${server}/uploads/images/gallery/kept.png`); return picture() }
    if (path === 'system') return { app_name: 'Yard wiki' }
    if (path === 'books') return all([book(1, 'Boats', 'boats'), book(2, 'Money', 'money')])
    if (path === 'chapters') return all([{ ...book(9, 'Wood', 'wood'), book_id: 1 }])
    if (path === 'comments') return all(world.comments)
    if (path === 'attachments') return all(world.files.filter(f => f.updated_at > (q.get('filter[updated_at:gt]') ?? '').replace(' ', 'T')))
    if (path === 'attachments/3') return { ...world.files[0], content: Buffer.from('%PDF-1.4 made up').toString('base64') }
    if (path === 'pages') return world.noPages ? new Response('{}', { status: 403 }) : all(world.pages.filter(p => p.updated_at > (q.get('filter[updated_at:gt]') ?? '').replace(' ', 'T')).map(({ html: _, comments: __, ...p }) => p))
    return world.pages.find(p => path === `pages/${p.id}`)
  })
  return { ...s, world }
}
const read = (s: Shelf, m: ReturnType<typeof made>, more = {}) => s.read(bookstack, m.fetch, { key, account: { with: { server, address }, ...more } })

test('knows that the token is right', async () => {
  const who = (k: string) => bookstack.who(new Web(made().fetch, 0), k, { server, address: ` ${address}` })
  assert.deepEqual(await who(`${key}\n`), { name: 'Yard wiki on wiki.example', me: '' })
  await assert.rejects(who('wrong'), /sign-in has ended/)
})

test('reads pages with pictures, files, tags and comments, books and chapters', async () => {
  const s = new Shelf()
  await read(s, made())
  assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['book:1', 'book:2', 'chapter:9', 'file:3', 'page:3', 'page:4', 'page:5'], 'whole', []])
  const i = s.item('page:5')
  assert.deepEqual([i.place, i.url, i.people, i.extra], ['Boats / Wood', `${server}/books/boats/page/p5`, ['Ana', 'Bo'], { labels: ['Season: spring', 'wood'] }])
  assert.deepEqual(i.parts!.slice(0, 3), [{ text: 'Hulls\nSand & paint\nA hull' }, { text: 'Bo: Longer?', place: '2026-01-07' }, { text: 'Ana: Yes', place: '2026-01-07' }])
  assert.equal(i.parts!.filter(p => p.picture).length, 2)
  const f = s.item('file:3')
  assert.deepEqual([f.title, f.file, f.place, f.url, s.pictures.get('3/Prices.pdf')?.toString()], ['Prices', '3/Prices.pdf', 'Boats / Wood / Hulls', `${server}/attachments/3`, '%PDF-1.4 made up'])
})

test('asks only for what changed or was talked about, and sees what is gone', async () => {
  const m = made(), s = new Shelf()
  await read(s, m)
  m.asked.length = 0
  await read(s, m)
  assert.deepEqual([m.asked.length, s.put, s.gone], [5, [], []])

  Object.assign(m.world.pages[2]!, { name: 'Wages', updated_at: new Date().toISOString() })
  m.world.pages[1]!.comments.active.push(says('<p>Hemp?</p>', bo))
  m.world.comments = [{ commentable_type: 'page', commentable_id: 4 }]
  await read(s, m)
  assert.deepEqual([s.put.sort(), s.item('page:3').title, s.text('page:4')], [['page:3', 'page:4'], 'Wages', 'Ropes text\nBo: Hemp?'])

  const c = JSON.parse(s.cursor!) as { at: { whole: number } }
  c.at.whole = 0
  s.cursor = JSON.stringify(c)
  m.world.pages.shift()
  m.world.files = []
  await read(s, m)
  assert.deepEqual([[...s.items.keys()].sort(), s.put, s.done], [['book:1', 'book:2', 'chapter:9', 'page:3', 'page:4'], [], 'whole'])
})

test('leaves out what the user does not want, and goes on when pages are refused', async () => {
  const m = made(), s = new Shelf()
  await read(s, m, { skip: ['Money', 'Wood'] })
  assert.deepEqual([...s.items.keys()].sort(), ['book:1', 'page:4'])
  m.world.noPages = true
  const o = new Shelf()
  await read(o, m)
  assert.deepEqual([o.done, o.warnings, o.items.size], ['part', ['Pages could not be read.'], 4])
})
