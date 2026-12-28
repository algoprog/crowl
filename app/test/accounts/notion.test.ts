import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { test } from 'node:test'
import { notion, said } from '../../src/main/accounts/readers/notion'
import { Web } from '../../src/main/accounts/web'
import { Shelf, picture, service } from './kit'

// A made-up workspace that answers as the published reference of Notion's API says (Notion-Version 2026-12-01).

const key = 'ntn_made_up', MIN = 60_000, HOUR = 60 * MIN
/** A number as Notion makes them, from a name. */
const no = (s: string) => createHash('sha1').update(s).digest('hex').slice(0, 32).replace(/(.{8})(.{4})(.{4})(.{4})(.{12})/, '$1-$2-$3-$4-$5')
const flat = (id: string) => id.replaceAll('-', '')
const ago = (ms: number) => new Date(Math.floor((Date.now() - ms) / MIN) * MIN).toISOString()
const rich = (s: string) => (s ? [{ type: 'text', plain_text: s, href: null }] : [])
const user = (s: string) => ({ object: 'user', id: no(s) })
const at = (title: string, id: string) => `https://app.notion.com/p/${title}-${flat(id)}`
const signed = (name: string) => `https://prod-files-secure.s3.us-west-2.amazonaws.com/space/${no(name)}/${encodeURIComponent(name)}?X-Amz-Date=1&amp;X-Amz-Signature=secret`
const plain = (name: string) => signed(name).replaceAll('&amp;', '&')

type Up = Record<string, string | boolean>
interface Made { object: string; id: string; name: string; parent: Up; last_edited_time: string; in_trash: boolean; properties: Record<string, { type: string } & Record<string, unknown>>; [more: string]: unknown }
const thing = (object: string, name: string, parent: Up, old: number, more = {}): Made => ({ object, id: no(name), name, parent, created_time: ago(old + 100 * HOUR), last_edited_time: ago(old), created_by: user('ana'), last_edited_by: user('ana'), in_trash: false, is_archived: false, url: at(name, no(name)), public_url: null, properties: { title: { id: 'title', type: 'title', title: rich(name) } }, ...more })
const TOP = { type: 'workspace', workspace: true }, on = (s: string) => ({ type: 'page_id', page_id: no(s) })
const row = (name: string, table: string, old: number, columns = {}) => thing('page', name, { type: 'data_source_id', data_source_id: no(table), database_id: no(`${table} base`) }, old, { properties: { Name: { id: 'title', type: 'title', title: rich(name) }, ...columns } })
const table = (name: string, page: string, old: number, columns: string[]) => thing('data_source', name, { type: 'database_id', database_id: no(`${name} base`) }, old, { title: rich(name), description: rich(`All about ${name}`), database_parent: on(page), properties: Object.fromEntries(columns.map(c => [c, { id: c, type: 'rich_text' }])) })
const comment = (who: string, name: string, text: string, id = text) => ({ object: 'comment', id: no(id), discussion_id: no('talk'), created_time: ago(9 * HOUR), last_edited_time: ago(9 * HOUR), created_by: user(who), rich_text: rich(text), display_name: { type: 'user', resolved_name: name } })

function acme() {
  const world = {
    all: [
      thing('page', 'Boats', TOP, 5 * HOUR, { last_edited_by: user('bo') }), thing('page', 'Rope', on('Boats'), 30 * HOUR), thing('page', 'Deck', { type: 'block_id', block_id: no('toggle') }, 40 * HOUR),
      thing('page', 'Attic', on('Rope'), 9000 * HOUR), table('Fleet', 'Boats', 50 * HOUR, ['Name', 'Status']), table('Crew', 'Rope', 60 * HOUR, ['Name']),
      row('Swallow', 'Fleet', 20 * HOUR, {
        Status: { id: 'a', type: 'status', status: { name: 'Afloat' } }, Wood: { id: 'b', type: 'multi_select', multi_select: [{ name: 'Oak' }, { name: 'Larch' }] }, Built: { id: 'c', type: 'date', date: { start: '2026-02-03', end: '2026-03-01', time_zone: null } },
        Owner: { id: 'd', type: 'people', people: [{ ...user('cy'), name: 'Cy Ode' }, user('dee')] }, Dry: { id: 'e', type: 'checkbox', checkbox: true }, Length: { id: 'f', type: 'formula', formula: { type: 'number', number: 4.5 } }, Nothing: { id: 'g', type: 'rich_text', rich_text: [] },
        Sister: { id: 'h', type: 'relation', relation: [{ id: no('Tern') }], has_more: false }, Share: { id: 'i', type: 'rollup', rollup: { type: 'array', array: [{ type: 'number', number: 1 }, { type: 'select', select: { name: 'Half' } }], function: 'show_original' } },
        No: { id: 'j', type: 'unique_id', unique_id: { prefix: 'BOAT', number: 7 } }, Papers: { id: 'k', type: 'files', files: [{ name: 'deed.pdf', type: 'file', file: { url: plain('deed.pdf'), expiry_time: ago(-HOUR) } }] }, Go: { id: 'l', type: 'button', button: {} }, Seen: { id: 'm', type: 'last_edited_time', last_edited_time: ago(0) },
      }),
      row('Tern', 'Fleet', 45 * HOUR), row('Cook', 'Crew', 70 * HOUR),
    ],
    text: {
      Boats: `# Harbour\n\nWe met <mention url="user://${no('bo')}">Bo Kim</mention> on <date start="2026-03-02" start-time="09:30" />.\n\n<toggle>\nMore\n\n<page url="${at('Deck', no('Deck'))}">\nDeck\n</page>\n</toggle>\n\n![The old pier](${signed('pier.png')})\n\n<pdf source="${signed('plan.pdf')}">\nThe plan\n</pdf>\n\n<page url="${at('Rope', no('Rope'))}">\nRope\n</page>\n\n<database url="${at('Fleet', no('Fleet base'))}" data-source-url="collection://${no('Fleet')}" inline="true">\nFleet\n</database>\n\n<folder url="${at('Drawings', no('Drawings'))}">\nDrawings\n</folder>`,
      Drawings: `<file source="${signed('hull.docx')}" url="${at('hull', no('hull'))}">\nhull.docx\n</file>`,
      Rope: `We need <span discussion-urls="discussion://${no('Rope')}/${no('line')}/${no('talk')}">rope</span>.\n\n<database url="${at('Crew', no('Crew base'))}">\nCrew\n</database>\n\n<page url="${at('Attic', no('Attic'))}">\nAttic\n</page>`,
    } as Record<string, string>,
    comments: { Boats: [comment('bo', 'Bo Kim', 'Nice')], line: [comment('eve', 'Eve Zed', 'How long?')] } as Record<string, ReturnType<typeof comment>[]>,
    /** Search does not name everything. */
    unlisted: ['Attic', 'Crew', 'Cook', 'Swallow'], most: 1000, refuse: {} as Record<string, number>, workspace: 'Acme' as string | null, pieces: {} as Record<string, unknown>,
  }
  const of = (id: string) => world.all.find(t => t.id === id)
  const short = (t: Made) => { const { name: _, ...x } = t; return t.object === 'page' ? { ...x, properties: Object.fromEntries(Object.entries(t.properties).filter(([, p]) => p.type === 'title')) } : x }
  /** Two at a time, and no more than Notion names for one question. */
  const paged = (all: Made[], from: unknown) => {
    const n = Number(String(from ?? '').slice(0, 8)) || 0, list = all.slice(0, world.most), more = n + 2 < list.length
    return { object: 'list', type: 'page_or_data_source', results: list.slice(n, n + 2).map(short), has_more: more, next_cursor: more ? `${String(n + 2).padStart(8, '0')}-0000-4000-8000-000000000000` : null, request_status: all.length > list.length ? { type: 'incomplete', incomplete_reason: 'query_result_limit_reached' } : { type: 'complete' } }
  }
  const by = (field: string, direction: string) => (a: Made, b: Made) => String(a[field]).localeCompare(String(b[field])) * (direction === 'descending' ? -1 : 1)
  const s = service(({ url, method, headers, json }) => {
    if (url.host !== 'api.notion.com') {
      assert.equal(url.host, 'prod-files-secure.s3.us-west-2.amazonaws.com')
      assert.deepEqual([method, headers.authorization, headers['notion-version']], ['GET', undefined, undefined])
      return url.searchParams.get('X-Amz-Signature') !== 'secret' ? new Response('', { status: 403 }) : url.pathname.endsWith('.png') ? picture() : new Response('made up')
    }
    assert.equal(headers['notion-version'], '2026-12-01')
    if (headers.authorization !== `Bearer ${key}`) return Response.json({ object: 'error', status: 401, code: 'unauthorized' }, { status: 401 })
    const path = url.pathname.replace('/v1/', ''), [what, id = '', then] = path.split('/'), name = Object.keys({ ...world.text, ...world.comments }).find(k => no(k) === id) ?? of(id)?.name ?? ''
    // it only ever reads
    assert.ok(method === 'GET' || (method === 'POST' && (path === 'search' || (what === 'data_sources' && then === 'query'))), `${method} ${path}`)
    const refuse = world.refuse[`${what}/${name}${then ? `/${then}` : ''}`] ?? world.refuse[what!]
    if (refuse) return Response.json({ object: 'error', status: refuse, code: 'made_up', message: name }, { status: refuse, headers: refuse === 529 ? { 'retry-after': '0.001' } : {} })
    if (path === 'users/me') return { object: 'user', id: no('bot'), type: 'bot', name: 'Crowler', bot: { owner: { type: 'user', user: { ...user('ana'), name: 'Ana Li' } }, workspace_name: world.workspace, workspace_id: no('space') } }
    if (path === 'search') {
      const { filter, sort, start_cursor, page_size } = json as { filter?: { in_trash?: boolean }; sort: { timestamp: string; direction: string }; start_cursor?: string; page_size: number }
      assert.deepEqual([sort.timestamp, page_size], ['last_edited_time', 100])
      return paged(world.all.filter(t => t.in_trash === (filter?.in_trash ?? false) && !world.unlisted.includes(t.name)).sort(by('last_edited_time', sort.direction)), start_cursor)
    }
    if (what === 'data_sources' && then === 'query') {
      const { filter, sorts, start_cursor } = json as { filter?: { and: { timestamp: string; [of: string]: unknown }[] }; sorts: { timestamp: string; direction: string }[]; start_cursor?: string }
      const fits = (t: Made) => (filter?.and ?? []).every(f => { const { on_or_after: a, on_or_before: b } = f[f.timestamp] as { on_or_after?: string; on_or_before?: string }, v = Date.parse(String(t[f.timestamp])); return (!a || v >= Date.parse(a)) && (!b || v <= Date.parse(b)) })
      return of(id) && !of(id)!.in_trash ? paged(world.all.filter(t => t.parent.data_source_id === id && !t.in_trash && fits(t)).sort(by(sorts[0]!.timestamp, sorts[0]!.direction)), start_cursor) : undefined
    }
    if (what === 'data_sources' || (what === 'pages' && !then)) return of(id)?.object === (what === 'pages' ? 'page' : 'data_source') ? { ...of(id), name: undefined } : undefined
    if (what === 'databases') return id === no('Crew base') ? { object: 'database', id, title: rich('Crew'), parent: on('Rope'), data_sources: [{ id: no('Crew'), name: 'Crew' }] } : undefined
    if (what === 'blocks') return id === no('toggle') ? { object: 'block', id, type: 'toggle', parent: on('Boats') } : undefined
    if (then === 'markdown') { assert.equal(url.searchParams.get('include_transcript'), 'true'); return world.pieces[id] ?? (of(id) || world.text[name] ? { object: 'page_markdown', id, markdown: world.text[name] ?? '', truncated: false, unknown_block_ids: [] } : undefined) }
    if (what === 'comments') { const k = Object.keys(world.comments).find(k => no(k) === url.searchParams.get('block_id')); return { object: 'list', type: 'comment', results: world.comments[k ?? ''] ?? [], has_more: false, next_cursor: null } }
  })
  const asks = () => s.asked.map(a => `${a.url.pathname.replace('/v1/', '')}${a.url.searchParams.get('block_id') ?? ''}`)
  return { ...s, world, asks, of: (name: string) => world.all.find(t => t.name === name)! }
}
type World = ReturnType<typeof acme>
const read = (s: Shelf, a: World, more = {}, stop?: AbortSignal) => { a.asked.length = 0; return s.read(notion, a.fetch, { key, account: more, ...(stop ? { stop } : {}) }) }
/** As if a day had passed. */
const later = (s: Shelf) => { const c = JSON.parse(s.cursor) as { at: { whole: number } }; c.at.whole = 0; s.cursor = JSON.stringify(c) }
const names = (a: World, ids: string[]) => ids.map(id => a.world.all.find(t => t.id === id)?.name ?? id.replace(/[\da-f-]{36}\.\w+/, '')).sort()
const EVERYTHING = ['Attic', 'Boats', 'Cook', 'Crew', 'Deck', 'Fleet', 'Rope', 'Swallow', 'Tern', 'file:', 'file:', 'file:']

test('knows whose token it is, and for which workspace', async () => {
  const a = acme(), who = (k = key) => notion.who(new Web(a.fetch, 0), k, { server: '', address: '' })
  assert.deepEqual(await who(), { name: 'Acme', me: `${no('space')} ${no('ana')}` })
  a.world.workspace = null
  assert.equal((await who())!.name, 'Ana Li on Notion')
  await assert.rejects(who('wrong'), /sign-in has ended/)
  a.world.refuse.users = 403
  await assert.rejects(who(), /capability “Notion API”/)
})

test('reads pages, rows and tables, with comments, pictures and documents', async () => {
  const a = acme(), s = new Shelf()
  await read(s, a)
  assert.deepEqual([names(a, [...s.items.keys()]), s.done, s.warnings], [EVERYTHING, 'whole', []])

  const b = s.item(no('Boats'))
  assert.deepEqual([b.title, b.kind, b.place, b.author, b.people, b.url, b.modified], ['Boats', 'note', 'Acme', 'Ana Li', ['Ana Li', 'Bo Kim'], at('Boats', no('Boats')), Date.parse(a.of('Boats').last_edited_time)])
  assert.equal(b.parts![0]!.text, '# Harbour\n\nWe met @Bo Kim on 2026-03-02 09:30.\n\nMore\n\nDeck\n\nThe old pier\n\nplan.pdf The plan\n\nRope\n\nFleet\n\nDrawings\n\nDrawings\nhull.docx')
  assert.deepEqual(b.parts!.slice(1).map(p => [p.text, Boolean(p.picture)]), [['Bo Kim: Nice', false], ['The old pier', true]])
  assert.equal(s.pictures.size, 4)

  const r = s.item(no('Swallow'))
  assert.equal(r.parts![0]!.text, 'Status: Afloat\nWood: Oak, Larch\nBuilt: 2026-02-03 to 2026-03-01\nOwner: Cy Ode\nDry: yes\nLength: 4.5\nSister: Tern\nShare: 1, Half\nNo: BOAT-7\nPapers: deed.pdf')
  assert.deepEqual([r.place, r.people, r.extra], ['Acme / Boats / Fleet', ['Ana Li', 'Cy Ode'], { status: 'Afloat' }])
  assert.deepEqual([s.text(no('Fleet')), s.item(no('Fleet')).place], ['All about Fleet\nColumns: Name, Status', 'Acme / Boats'])
  // a comment on some words of the page lies elsewhere than one on the page
  assert.deepEqual([s.text(no('Rope')), s.item(no('Rope')).people], ['We need rope.\n\nCrew\n\nAttic\nEve Zed: How long?', ['Ana Li', 'Eve Zed']])
  assert.deepEqual([s.item(no('Deck')).place, s.item(no('Attic')).place, s.item(no('Cook')).place], ['Acme / Boats', 'Acme / Boats / Rope', 'Acme / Boats / Rope / Crew'])
  const files = [...s.items.values()].filter(i => i.file)
  assert.deepEqual(files.map(f => [f.title, f.place]).sort(), [['The plan', 'Acme / Boats'], ['deed.pdf', 'Acme / Boats / Fleet / Swallow'], ['hull.docx', 'Acme / Boats']])
  assert.ok(!JSON.stringify([...s.items.values()]).includes('secret'))
})

test('asks only for what changed', async () => {
  const a = acme(), s = new Shelf()
  await read(s, a)
  await read(s, a)
  assert.deepEqual([s.put, s.gone, s.done], [[], [], 'part'])
  assert.deepEqual(a.asks(), ['users/me', 'search', 'search', ...['Swallow', 'Crew'].map(n => `data_sources/${n === 'Swallow' ? no('Fleet') : no('Crew')}/query`)])

  // a row that search does not name, and a page written this very minute, which is read once more
  Object.assign(a.of('Swallow'), { last_edited_time: ago(10 * MIN) })
  Object.assign(a.of('Deck'), { last_edited_time: ago(0) })
  await read(s, a)
  assert.deepEqual(names(a, s.put), ['Deck', 'Swallow'])
  a.world.text.Deck = 'A second word in the same minute'
  await read(s, a)
  assert.deepEqual([names(a, s.put), s.text(no('Deck'))], [['Deck'], 'A second word in the same minute'])

  // once a day all is gone through: what Notion does not list by itself, and new comments
  await read(s, a)
  a.world.comments.Rope = [comment('bo', 'Bo Kim', 'Hemp')]
  a.world.text.Attic = 'Dusty'
  Object.assign(a.of('Attic'), { last_edited_time: ago(3 * HOUR) })
  later(s)
  await read(s, a)
  assert.deepEqual([names(a, s.put).filter(n => n !== 'Deck'), s.gone, s.done], [['Attic', 'Rope'], [], 'whole'])
  assert.match(s.text(no('Rope')), /Bo Kim: Hemp/)
})

test('takes out what is in the bin or gone, with what was inside', async () => {
  const a = acme(), s = new Shelf()
  await read(s, a)
  Object.assign(a.of('Rope'), { in_trash: true, last_edited_time: ago(MIN) })
  await read(s, a)
  assert.deepEqual(names(a, s.gone), ['Attic', 'Cook', 'Crew', 'Rope'])

  const b = acme(), t = new Shelf()
  await read(t, b)
  b.world.all = b.world.all.filter(x => x.name !== 'Swallow' && x.name !== 'Attic')
  b.world.text.Rope = 'We need rope.'
  await read(t, b)
  assert.deepEqual(t.gone, [])
  later(t)
  await read(t, b)
  assert.deepEqual([t.gone.length, t.done, t.items.has(no('Swallow')), t.items.has(no('Attic'))], [3, 'whole', false, false])
  // nothing more is asked for what is gone
  later(t)
  await read(t, b)
  assert.deepEqual([t.gone, t.put], [[], []])

  // a table is gone, and its rows with it, whatever Notion still says about one of them
  const c = acme(), u = new Shelf()
  await read(u, c)
  c.world.all = c.world.all.filter(x => x.name !== 'Crew')
  later(u)
  await read(u, c)
  assert.deepEqual([names(acme(), u.gone), c.asks().includes(`pages/${no('Cook')}`)], [['Cook', 'Crew'], false])
  // but when Notion lists nothing at all, that is no reason to throw anything away
  c.world.unlisted = c.world.all.map(x => x.name)
  u.cursor = ''
  await read(u, c)
  assert.deepEqual([u.gone, u.done], [[], 'part'])
})

test('finds everything where Notion cuts its lists off', async () => {
  const a = acme(), s = new Shelf()
  a.world.all.push(...Array.from({ length: 9 }, (_, n) => row(`Buoy ${n}`, 'Fleet', (200 + n) * HOUR)))
  a.world.most = 4
  a.world.unlisted.push('Rope')
  await read(s, a)
  assert.deepEqual([[...s.items.values()].filter(i => i.title.startsWith('Buoy')).length, s.items.has(no('Rope')), s.items.has(no('Cook'))], [9, true, true])

  // and a page so long that it comes in pieces, some of which are not for this user
  a.world.pieces[no('Boats')] = { object: 'page_markdown', id: no('Boats'), markdown: `One\n\n<unknown url="${at('Boats', no('Boats'))}#${flat(no('part'))}" alt="toggle" />\n\nFour`, truncated: true, unknown_block_ids: [no('part'), no('locked')] }
  a.world.pieces[no('part')] = { object: 'page_markdown', id: no('part'), markdown: 'Two', truncated: true, unknown_block_ids: [no('deep')] }
  a.world.pieces[no('deep')] = { object: 'page_markdown', id: no('deep'), markdown: 'Three $1', truncated: false, unknown_block_ids: [] }
  Object.assign(a.of('Boats'), { last_edited_time: ago(4 * MIN) })
  await read(s, a)
  assert.equal(s.item(no('Boats')).parts![0]!.text, 'One\n\nTwo\n\nFour\n\nThree $1')
})

test('goes on where it was stopped, and keeps to what is wanted', async () => {
  const a = acme(), s = new Shelf(), stop = new AbortController()
  let n = 0
  a.asked.length = 0
  await s.read(notion, async (url, init) => { if (url.includes('/markdown') && ++n > 3) stop.abort(); return a.fetch(url, init) }, { key, stop: stop.signal })
  assert.deepEqual([s.done, names(a, s.put).filter(x => !['Fleet', 'file:'].includes(x))], ['part', ['Boats', 'Swallow']])
  await read(s, a)
  assert.deepEqual([names(a, [...s.items.keys()]), s.done, s.put.includes(no('Boats'))], [EVERYTHING, 'whole', false])

  await read(s, a, { skip: ['Rope'] })
  assert.deepEqual(names(a, [...s.items.keys()]), EVERYTHING.filter(x => !['Attic', 'Cook', 'Crew', 'Rope'].includes(x)))
  await read(s, a, { keep: ['Fleet'] })
  assert.deepEqual(names(a, [...s.items.keys()]), ['Fleet', 'Swallow', 'Tern', 'file:'])
  await read(s, a, { days: 1 })
  assert.deepEqual(names(a, [...s.items.keys()]), ['Boats', 'Swallow', 'file:', 'file:', 'file:'])
})

test('says what could not be read, and never what is in it', async () => {
  const a = acme(), s = new Shelf()
  await read(s, a)
  Object.assign(a.of('Tern'), { last_edited_time: ago(5 * MIN) })
  a.world.refuse = { 'pages/Tern/markdown': 400, comments: 403, 'data_sources/Crew/query': 400 }
  later(s)
  await read(s, a)
  assert.deepEqual([names(a, [...s.items.keys()]), s.done], [EVERYTHING, 'part'])
  assert.deepEqual(s.warnings.sort(), ['A page in Notion could not be read: api.notion.com refused a request (error 400).', 'Notion did not let Crowler read comments.', 'The rows of a database in Notion could not be listed.'])

  // Notion has too much to do: that is not the fault of a page, and it is read the next time
  a.world.refuse = { pages: 529 }
  await read(s, a)
  assert.deepEqual([s.warnings, s.done, JSON.parse(s.cursor).at.todo], [['Notion is very busy just now. Crowler goes on later.'], 'part', [no('Tern')]])
  a.world.refuse = {}
  await read(s, a)
  assert.ok(s.put.includes(no('Tern')))

  await assert.rejects(s.read(notion, a.fetch, { key: 'ended' }), /sign-in has ended/)
  await assert.rejects(s.read(notion, async (url, init) => (url.endsWith('/search') ? Response.json({ found: 'a secret' }) : a.fetch(url, init)), { key }), /^Error: Notion answered in a form Crowler does not know \(a list\)/)
})

test('turns Notion’s kind of Markdown into plain words', () => {
  const words = (s: string) => said(s, url => (url.startsWith('user:') ? 'Bo' : 'Knots')).text
  assert.equal(words('<h2 color="blue">\nTide <b>table</b>\n</h2>\n\n<p />\n\n<callout icon="💡" color="gray_bg">\nMind the <s>gap</s><br />and the step\n</callout>'), '## Tide table\n\nMind the gap\nand the step')
  assert.equal(words('<ul>\n<li color="red">\nOne\n</li>\n</ul>\n\n<todo checked="true" color="green">\nPaid\n</todo>\n\n<quote color="red">\nSo\n</quote>\n\n<toggle heading="h3">\nMore\n\nInside\n</toggle>'), '- One\n\n- [x] Paid\n\n> So\n\n### More\n\nInside')
  assert.equal(words('<table header-row="true">\n<colgroup><col width="80" /></colgroup>\n<tr>\n<th>\nName\n</th>\n<td>\nTwo<br />lines\n</td>\n</tr>\n<tr>\n<td>\nTern\n</td>\n<td />\n</tr>\n</table>'), '| Name | Two lines |\n| Tern |  |')
  assert.equal(words('By <mention url="user://x" /> in <mention url="https://app.notion.com/p/x" />, <date start="2026-01-02" end="2026-01-04" />'), 'By @Bo in Knots, 2026-01-02 to 2026-01-04')
  assert.equal(words('A \\<b> is \\*not\\* a tag, 1 &lt; 2, and <strange>this</strange> stays'), 'A <b> is *not* a tag, 1 < 2, and <strange>this</strange> stays')
  assert.equal(words('```html\n<b>\\*as it is\\*</b>\n```\n\nand <code><page url="x"></code>'), '```html\n<b>\\*as it is\\*</b>\n```\n\nand <page url="x">')
  assert.equal(words('<bookmark source="https://pier.example/a?b=1&amp;c=2">\nThe pier\n</bookmark>\n\n<unknown url="https://app.notion.com/x" alt="breadcrumb" />\n\n<table-of-contents />\n\n<video source="https://film.example/1" />'), 'https://pier.example/a?b=1&c=2 The pier\n\nhttps://film.example/1')
  assert.equal(words('<meeting-notes view-url="x">\nMonday\n<meeting-notes-section-summary>\nWe sail\n</meeting-notes-section-summary>\n<meeting-notes-section-transcript>\nAhoy\n</meeting-notes-section-transcript>\n</meeting-notes>'), 'Monday\n\nWe sail\n\nAhoy')

  const s = said(`![A (small) boat](https://x.example/boat%20(1).png?X-Amz-Signature=q)\n\n<file source="https://x.example/a/b.docx?signature=q" />\n\n[here](https://x.example/z?X-Amz-Date=1&X-Amz-Signature=q)`, () => '')
  assert.deepEqual([s.text, s.files.map(f => f.name)], ['A (small) boat\n\nb.docx\n\n[here](https://x.example/z)', ['boat (1).png', 'b.docx']])
})
