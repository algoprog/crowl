import assert from 'node:assert/strict'
import { test } from 'node:test'
import { paperless } from '../../src/main/accounts/readers/paperless'
import { Web } from '../../src/main/accounts/web'
import { Shelf, service } from './kit'

const key = 'made-up', server = 'https://papers.example'
const doc = (id: number, title: string, modified: string, more = {}) => ({ id, title, content: `Words of ${title}`, correspondent: null, document_type: null, tags: [] as number[], created: '2026-01-01', modified, added: modified, archive_serial_number: null, original_file_name: `${title}.pdf`, archived_file_name: null, notes: [], custom_fields: [], ...more })

function made() {
  const world = {
    docs: [
      doc(1, 'Mooring bill', '2026-01-05T10:00:00+01:00', { correspondent: 7, document_type: 3, tags: [1, 2], archive_serial_number: 12, archived_file_name: '2026 Mooring/bill.pdf', notes: [{ note: 'Paid twice', created: '2026-01-06T00:00:00Z', user: { id: 1, username: 'ana', first_name: 'Ana', last_name: '' } }], custom_fields: [{ field: 1, value: 'EUR12.00' }, { field: 2, value: 'b' }, { field: 3, value: [1] }] }),
      doc(2, 'Letter', '2026-01-04T00:00:00Z'), doc(3, 'Payslip', '2026-01-03T00:00:00Z', { document_type: 4 }),
    ],
    noFile: new Set([2]), noNames: false,
  }
  const s = service(({ url, headers, method }) => {
    assert.equal(method, 'GET')
    assert.equal(url.origin, server)
    if (headers.authorization !== `Token ${key}`) return new Response('{}', { status: 401 })
    const q = url.searchParams, path = url.pathname.replace('/api/', ''), all = (results: object[]) => (world.noNames ? new Response('{}', { status: 403 }) : { next: null, results })
    if (path === 'ui_settings/') return world.noNames ? new Response('{}', { status: 403 }) : { user: { id: 1, username: 'ana', first_name: 'Ana', last_name: 'Reef' } }
    if (path === 'correspondents/') return all([{ id: 7, name: 'Harbour office' }])
    if (path === 'document_types/') return all([{ id: 3, name: 'Bill' }, { id: 4, name: 'Pay' }])
    if (path === 'tags/') return all([{ id: 1, name: 'boat' }, { id: 2, name: '2026' }])
    if (path === 'custom_fields/') return all([{ id: 1, name: 'Sum', data_type: 'monetary' }, { id: 2, name: 'State', data_type: 'select', extra_data: { select_options: [{ id: 'a', label: 'Open' }, { id: 'b', label: 'Paid' }] } }, { id: 3, name: 'See', data_type: 'documentlink' }])
    if (path === 'documents/') {
      const after = Date.parse(q.get('modified__gt') ?? '1970-01-01'), l = world.docs.filter(d => Date.parse(d.modified) > after), n = Number(q.get('page') ?? 1)
      // Paperless gives its own idea of its address here, which Crowler does not follow
      return { count: l.length, next: l.length > n * 2 ? 'http://localhost:8000/api/documents/?page=2' : null, results: l.slice(n * 2 - 2, n * 2) }
    }
    const id = Number(/^documents\/(\d+)\/download\/$/.exec(path)?.[1])
    if (id) return world.noFile.has(id) ? undefined : new Response('%PDF made up')
  })
  return { ...s, world }
}
const read = (s: Shelf, m: ReturnType<typeof made>, more = {}) => s.read(paperless, m.fetch, { key, account: { with: { server }, ...more } })

test('knows whose token it is, also when little may be seen', async () => {
  const m = made(), who = (k: string) => paperless.who(new Web(m.fetch, 0), k, { server, address: '' })
  assert.deepEqual(await who(key), { name: 'Ana Reef on papers.example', me: '1' })
  await assert.rejects(who('wrong'))
  m.world.noNames = true
  assert.deepEqual(await who(key), { name: 'papers.example', me: '' })
})

test('reads documents as files, with what is known about them', async () => {
  const s = new Shelf()
  await read(s, made())
  assert.deepEqual([[...s.items.keys()].sort(), s.done, s.warnings], [['1', '2', '3'], 'whole', []])
  const i = s.item('1')
  assert.deepEqual([i.file, i.place, i.author, i.people, i.url, i.extra], ['1/2026 Mooring-bill.pdf', 'Bill', 'Harbour office', ['Harbour office', 'Ana'], `${server}/documents/1/details`, { type: 'Bill', labels: ['boat', '2026'], number: '12' }])
  assert.deepEqual(i.parts, [{ text: 'Sum: EUR12.00\nState: Paid' }, { text: 'Ana: Paid twice', place: '2026-01-06' }])
  // the words Paperless read are used when the document itself cannot be had
  assert.deepEqual([s.item('2').file, s.item('2').kind, s.text('2')], [undefined, 'document', 'Words of Letter'])
})

test('asks only for what changed, and sees what is gone', async () => {
  const m = made(), s = new Shelf()
  await read(s, m)
  m.asked.length = 0
  await read(s, m)
  assert.deepEqual([m.asked.length, s.put], [5, []])
  Object.assign(m.world.docs[1]!, { title: 'Old letter', modified: new Date().toISOString() })
  await read(s, m)
  assert.deepEqual([s.put, s.gone, s.item('2').title], [['2'], [], 'Old letter'])

  const c = JSON.parse(s.cursor!) as { at: { whole: number } }
  c.at.whole = 0
  s.cursor = JSON.stringify(c)
  m.world.docs.shift()
  await read(s, m)
  assert.deepEqual([[...s.items.keys()].sort(), s.put, s.done], [['2', '3'], [], 'whole'])
})

test('leaves out what the user does not want', async () => {
  const s = new Shelf()
  await read(s, made(), { skip: ['Pay', 'boat'] })
  assert.deepEqual([...s.items.keys()], ['2'])
})
