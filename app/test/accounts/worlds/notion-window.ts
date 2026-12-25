import assert from 'node:assert/strict'
import type { Window } from '../../../src/main/accounts/web'
import { type Answer, picture, service } from '../kit'

type Row = Record<string, unknown> & { id: string }
export const NOW = Date.now(), MIN = 60_000
const text = (s: string) => [[s]]
/** Numbers as Notion makes them, from a short name. */
export const no = (s: string) => `${Buffer.from(s.padEnd(4, '.')).toString('hex').slice(0, 8)}-0000-4000-8000-000000000000`
const block = (id: string, type: string, up: string, more: object = {}, table = 'block'): Row => ({ id: no(id), type, alive: true, parent_id: no(up), parent_table: table, space_id: no('acme'), created_time: NOW - 9000 * MIN, last_edited_time: NOW - 5000 * MIN, created_by_id: no('ana'), last_edited_by_id: no('ana'), ...more })

/** A made-up workspace: a page with what pages have, one inside it, a database, and one page nobody has touched for long. */
export function acme() {
  const world = {
    block: [
      block('boat', 'page', 'acme', { properties: { title: text('Boats') }, content: ['txt', 'todo', 'tog', 'pic', 'pdf', 'far', 'num1', 'num2', 'tab', 'sub', 'db'].map(no), last_edited_time: NOW - 10 * MIN, discussions: [no('talk')] }, 'space'),
      block('txt', 'text', 'boat', { properties: { title: [['We met '], ['‣', [['u', no('bo')]]], [' on '], ['‣', [['d', { type: 'date', start_date: '2026-03-02' }]]], [' about the '], ['pier', [['b'], ['a', 'https://pier.example']]]] } }),
      block('todo', 'to_do', 'boat', { properties: { title: text('Paint it'), checked: [['Yes']] } }),
      block('tog', 'toggle', 'boat', { properties: { title: text('More') }, content: [no('fold')] }),
      block('fold', 'text', 'tog', { properties: { title: text('Folded away') } }),
      block('pic', 'image', 'boat', { properties: { source: [['attachment:aaaa:pier.png']], caption: text('The old pier') } }),
      block('pdf', 'pdf', 'boat', { properties: { source: [['attachment:bbbb:plan.pdf']], title: text('plan.pdf') } }),
      block('far', 'image', 'boat', { properties: { source: [['https://strange.example/x.png']] } }),
      block('num1', 'numbered_list', 'boat', { properties: { title: text('First') } }),
      block('num2', 'numbered_list', 'boat', { properties: { title: text('Second') } }),
      block('tab', 'table', 'boat', { format: { table_block_column_order: ['b', 'a'] }, content: [no('tr')] }),
      block('tr', 'table_row', 'tab', { properties: { a: text('4 m'), b: text('Length') } }),
      block('sub', 'page', 'boat', { properties: { title: text('Rope') }, content: [no('sub1')] }),
      block('sub1', 'text', 'sub', { properties: { title: text('We need rope.') } }),
      block('db', 'collection_view_page', 'boat', { format: { collection_pointer: { id: no('coll') } }, view_ids: [no('view')] }),
      block('row1', 'page', 'coll', { properties: { title: text('Anna'), st: text('Ready'), who: [['‣', [['u', no('bo')]]]], ok: [['Yes']] } }, 'collection'),
      block('row2', 'page', 'coll', { properties: { title: text('Berta') }, content: [no('r2t')] }, 'collection'),
      block('r2t', 'text', 'row2', { properties: { title: text('She leaks.') } }),
      block('old', 'page', 'acme', { properties: { title: text('Long ago') }, content: [] }, 'space'),
    ] as Row[],
    collection: [{ id: no('coll'), name: text('Fleet'), description: text('All our boats'), parent_id: no('db'), schema: { title: { name: 'Name', type: 'title' }, st: { name: 'Status', type: 'status' }, who: { name: 'Captain', type: 'person' }, ok: { name: 'Insured', type: 'checkbox' } } }] as Row[],
    notion_user: [{ id: no('ana'), name: 'Ana Li' }, { id: no('bo'), given_name: 'Bo', family_name: 'Kim' }] as Row[],
    discussion: [{ id: no('talk'), parent_id: no('boat'), comments: [no('c1')] }] as Row[],
    comment: [{ id: no('c1'), text: text('Which one first?'), created_by_id: no('bo'), created_time: NOW }] as Row[],
    cookie: 'made-up' as string | null, chunk: 6,
  }
  type Table = 'block' | 'collection' | 'notion_user' | 'discussion' | 'comment'
  const get = (table: Table, id: string) => world[table].find(r => r.id === id)
  const map = (table: Table, ids: string[], twice = false) => Object.fromEntries(ids.flatMap(id => { const v = get(table, id); return v ? [[id, twice ? { spaceId: no('acme'), value: { role: 'editor', value: v } } : { role: 'editor', value: v }]] : [] }))
  const pages = () => world.block.filter(b => /page|^collection_view/.test(String(b.type)) && b.alive !== false)
  const answer: Answer = ({ url, method, headers, json }) => {
    if (url.host === 'file.notion.com') return url.pathname.endsWith('.png') ? picture() : new Response('%PDF-1.4 made up')
    assert.deepEqual([url.host, method], ['app.notion.com', 'POST'])
    const what = url.pathname.replace('/api/v3/', '')
    // only requests that look; none that is known to change anything
    assert.ok(['getSpaces', 'search', 'loadPageChunk', 'syncRecordValuesMain', 'queryCollection', 'getSignedFileUrls'].includes(what), what)
    if (what === 'getSpaces') return { [no('me')]: { space: { [no('acme')]: { value: { value: { id: no('acme'), name: 'Acme', pages: [no('old')] } } } }, space_view: { v: { value: { id: 'v', space_id: no('acme'), bookmarked_pages: [no('sub')] } } } } }
    assert.deepEqual([headers['x-notion-active-user-header'], headers['x-notion-space-id']], [no('me'), no('acme')])
    if (what === 'search') {
      const { field, direction } = json.sort as { field: string; direction: string }, by = field === 'created' ? 'created_time' : 'last_edited_time'
      // the search does not know everything
      const all = pages().filter(b => b.id !== no('old') && b.parent_table !== 'collection').sort((a, b) => (Number(a[by]) - Number(b[by])) * (direction === 'asc' ? 1 : -1))
      return { results: all.map(b => ({ id: b.id, score: 1 })), total: all.length, recordMap: { __version__: 3, block: map('block', all.map(b => b.id)) } }
    }
    if (what === 'loadPageChunk') {
      const page = get('block', (json.page as { id: string }).id), n = json.chunkNumber as number
      if (!page) return { recordMap: {}, cursor: { stack: [] } }
      const content = (page.content as string[] | undefined) ?? [], now = content.slice(n * world.chunk, (n + 1) * world.chunk), up = page.parent_table === 'collection' ? [no('coll')] : []
      return { recordMap: { __version__: 3, block: map('block', [page.id, String(page.parent_id), ...now, no('tr')], true), collection: map('collection', page.id === no('db') || up.length || now.includes(no('db')) ? [no('coll')] : [], true), discussion: map('discussion', (page.discussions as string[] | undefined) ?? []) }, cursor: { stack: (n + 1) * world.chunk < content.length ? [[{ id: page.id, index: 1 }]] : [] } }
    }
    if (what === 'syncRecordValuesMain') {
      const out: Record<string, object> = {}
      for (const { pointer: p } of json.requests as { pointer: { table: Table; id: string } }[]) out[p.table] = { ...out[p.table], ...map(p.table, [p.id], true) }
      return { recordMap: out }
    }
    if (what === 'queryCollection') { const rows = world.block.filter(b => b.parent_id === no('coll') && b.alive !== false).map(b => b.id); return { result: { type: 'reducer', reducerResults: { collection_group_results: { type: 'results', blockIds: rows.slice(0, 1), hasMore: rows.length > 1 } } }, allBlockIds: rows, recordMap: { __version__: 3, block: map('block', rows.slice(0, 1), true), collection: map('collection', [no('coll')], true) } } }
    return { signedUrls: (json.urls as { url: string }[]).map(u => `https://file.notion.com/f/f/${u.url.split(':').pop()}?signature=made-up`) }
  }
  const s = service(answer)
  const window: Window = { cookie: async (url, name) => (url === 'https://app.notion.com' && name === 'token_v2' ? world.cookie : null), run: async () => { throw new Error('no page is needed') } }
  const edit = (id: string, more: object) => Object.assign(get('block', no(id))!, { last_edited_time: Date.now(), ...more })
  return { ...s, answer, world, window, edit, block, asks: () => s.asked.map(a => a.url.pathname.replace('/api/v3/', '')) }
}
