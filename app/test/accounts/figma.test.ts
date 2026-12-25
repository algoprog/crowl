import assert from 'node:assert/strict'
import { test } from 'node:test'
import { figma } from '../../src/main/accounts/readers/figma'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

const key = 'figd_made-up', address = 'https://www.figma.com/files/team/77/Yard https://www.figma.com/design/Lonely0000/x?node-id=1', mine = { key, account: { with: { address } } }
const node = (id: string, type: string, name: string, more = {}) => ({ id, type, name, absoluteBoundingBox: { width: 800, height: 600 }, ...more })
const file = (key: string, name: string, last_modified: string) => ({ key, name, last_modified, thumbnail_url: `https://pics.example/${key}` })

function made() {
  const world = {
    files: { 1: [file('Hull000000', 'Hull', '2026-01-03T00:00:00Z')], 2: [file('Rope000000', 'Rope', '2026-01-02T00:00:00Z')] } as Record<string, ReturnType<typeof file>[]>,
    said: [{ id: 'c1', message: 'Longer?', user: { handle: 'Bo' }, created_at: '2026-01-03T00:00:00Z', resolved_at: null }, { id: 'c2', message: 'Yes', user: { handle: 'Ana' }, created_at: '2026-01-04T00:00:00Z', resolved_at: null, parent_id: 'c1' }],
    limited: false, quiet: false,
  }
  const doc = { document: node('0', 'DOCUMENT', 'x', { children: [
    node('0:1', 'CANVAS', 'Plans', { children: [node('1:2', 'FRAME', 'Side view', { children: [node('1:3', 'TEXT', 't', { characters: 'Length: 7 m' }), node('1:4', 'TEXT', 't', { characters: 'Length: 7 m' }), node('1:5', 'TEXT', 't', { characters: 'Old', visible: false })] }), node('1:6', 'STICKY', 's', { characters: 'Ask Bo' })] }),
    node('0:2', 'CANVAS', 'Empty', { children: [] }),
  ] }) }
  const s = service(({ url, headers, method }) => {
    assert.equal(method, 'GET')
    if (url.host === 'pics.example') { assert.equal(headers['x-figma-token'], undefined); return picture() }
    assert.equal(url.host, 'api.figma.com')
    if (headers['x-figma-token'] !== key) return new Response('', { status: 403 })
    const path = url.pathname
    if (path === '/v1/me') return { id: 'u1', handle: 'Ana', email: 'x' }
    if (path === '/v2/teams/77/folders') return { name: 'Yard', folders: [{ id: '1', name: 'Boats' }] }
    if (path === '/v2/folders/1/folders') return { name: 'Boats', folders: [{ id: '2', name: 'Parts' }] }
    if (path === '/v2/folders/2/folders') return { name: 'Parts', folders: [] }
    if (path === '/v2/folders/1/files' || path === '/v2/folders/2/files') { const id = path.split('/')[3]!; return { name: id === '1' ? 'Boats' : 'Parts', files: world.files[id] } }
    if (path === '/v1/files/Lonely0000/meta') return { file: { name: 'Lonely', folder_name: 'Drafts', last_touched_at: '2026-01-01T00:00:00Z' } }
    if (world.quiet && path.includes('Rope')) return new Response('', { status: 429, headers: { 'retry-after': '90000' } })
    if (path.endsWith('/comments')) return { comments: path.includes('Hull') ? world.said : [] }
    if (world.limited) return new Response('', { status: 429, headers: { 'retry-after': '90000' } })
    if (path.startsWith('/v1/images/')) { assert.equal(url.searchParams.get('ids'), '1:2'); return { images: { '1:2': 'https://pics.example/frame' } } }
    if (path.startsWith('/v1/files/')) return doc
  })
  return { ...s, world }
}

test('knows whose key it is, and asks for the address of a team', async () => {
  const who = (k: string, at: string) => figma.who(new Web(made().fetch, 0), k, { server: '', address: at })
  assert.deepEqual(await who(`${key} `, address), { name: 'Ana on Figma', me: 'u1' })
  assert.equal(await who('figd_unmade', address), null)
  await assert.rejects(who(key, 'www.figma.com'), /not the address of a team/)
})

test('reads files with their texts, frames and comments', async () => {
  const s = new Shelf()
  await s.read(figma, made().fetch, mine)
  assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['Hull000000', 'Lonely0000', 'Rope000000', 'comments:Hull000000'], 'whole', []])
  assert.deepEqual([s.item('Hull000000').place, s.item('Rope000000').place, s.item('Lonely0000').place], ['Yard / Boats', 'Yard / Boats / Parts', 'Drafts'])
  assert.equal(s.text('Hull000000'), 'Side view\nLength: 7 m\n\nAsk Bo\nSide view')
  assert.deepEqual(s.item('Hull000000').parts!.at(-1), { picture: 'Hull000000/1-2.jpg', text: 'Side view', place: 'Plans' })
  assert.deepEqual([s.text('comments:Hull000000'), s.item('comments:Hull000000').extra], ['Bo: Longer?\nAna: Yes', { messages: 2, open: 1 }])
})

test('asks for the contents of changed files only, and sees what is gone', async () => {
  const m = made(), s = new Shelf()
  await s.read(figma, m.fetch, mine)
  m.asked.length = 0
  await s.read(figma, m.fetch, mine)
  assert.deepEqual([m.asked.length, s.put, s.gone], [7, [], []])

  m.world.files[1]![0] = file('Hull000000', 'New hull', '2026-01-09T00:00:00Z')
  m.world.files[2] = []
  await s.read(figma, m.fetch, mine)
  assert.deepEqual([s.put, s.gone, s.item('Hull000000').title], [['Hull000000'], ['Rope000000'], 'New hull'])
})

test('still knows files by name when Figma lets no contents be read, and leaves it alone for a while', async () => {
  const m = made(), s = new Shelf()
  m.world.limited = true
  await s.read(figma, m.fetch, { key, account: { with: { address }, skip: ['Parts'] } })
  assert.deepEqual([[...s.items.keys()].sort(), s.text('Hull000000'), s.pictures.has('Hull000000/small.png'), s.warnings.length], [['Hull000000', 'Lonely0000', 'comments:Hull000000'], 'Hull', true, 1])
  m.asked.length = 0
  await s.read(figma, m.fetch, { key, account: { with: { address }, skip: ['Parts'] } })
  assert.ok(!m.asked.some(a => /^\/v1\/files\/\w+$/.test(a.url.pathname)))
})

test('goes on with the comments where Figma asked for a pause', async () => {
  const m = made(), s = new Shelf(), asked = () => m.asked.filter(a => a.url.pathname.endsWith('/comments')).map(a => a.url.pathname.split('/')[3])
  m.world.quiet = true
  await s.read(figma, m.fetch, mine)
  assert.deepEqual([asked(), s.items.size, s.warnings.length], [['Hull000000', 'Rope000000'], 4, 1])
  m.world.quiet = false
  m.asked.length = 0
  const c = JSON.parse(s.cursor!) as { at: { wait: number } }
  c.at.wait = 0
  s.cursor = JSON.stringify(c)
  await s.read(figma, m.fetch, mine)
  assert.deepEqual([asked(), s.done, s.gone, s.text('Hull000000')], [['Rope000000', 'Lonely0000'], 'whole', [], 'Side view\nLength: 7 m\n\nAsk Bo\nSide view'])
})
