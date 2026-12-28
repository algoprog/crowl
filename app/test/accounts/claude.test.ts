import assert from 'node:assert/strict'
import { test } from 'node:test'
import { claude } from '../../src/main/accounts/readers/claude'
import { Web } from '../../src/main/accounts/web'
import { type Asked, Shelf, picture, service } from './kit'
import { guard, page } from './worlds/page'

const NOBODY = { server: '', address: '' }, date = (n: number) => new Date(Date.parse('2026-05-04T10:00:00Z') + n * 60_000).toISOString()
type Said = { sender: string; content?: object[]; uuid?: string; parent_message_uuid?: string; [k: string]: unknown }
const human = (text: string, more: object = {}): Said => ({ sender: 'human', content: [{ type: 'text', text }], ...more }), ai = (...content: (string | object)[]): Said => ({ sender: 'assistant', content: content.map(c => (typeof c === 'string' ? { type: 'text', text: c } : c)) })
const uses = (name: string, input: object) => ({ type: 'tool_use', id: 't', name, input })
const talk = (name: string, ...said: Said[]) => ({ name, current_leaf_message_uuid: `m${said.length - 1}`, chat_messages: [...said.map((m, n) => ({ uuid: `m${n}`, parent_message_uuid: n ? `m${n - 1}` : '00000000-0000-4000-8000-000000000000', created_at: date(n), ...m })), { uuid: 'x', parent_message_uuid: 'm0', sender: 'assistant', content: [{ type: 'text', text: 'Another answer, not shown' }] }] })

function world() {
  const o = {
    signed: true, guarded: false, account: true, newer: true,
    orgs: [{ uuid: 'home', name: 'Mine', capabilities: ['chat', 'claude_pro'] }, { uuid: 'code', name: 'For programs', capabilities: ['api'] }] as { uuid: string; name: string; capabilities?: string[] }[],
    chats: {
      boats: talk('Boats', { sender: 'assistant', content: [uses('prepare_session', {})] }, human('Which rope?', { files: [{ file_uuid: 'pier', file_name: 'Our pier.png', file_kind: 'image' }, { file_uuid: 'plan', file_name: 'plan.pdf', file_kind: 'document' }], attachments: [{ file_name: '', extracted_content: 'A long text that was pasted' }] }),
        ai({ type: 'thinking', thinking: 'thinking aloud' }, 'Nylon.', uses('Bash', { command: 'ls' }), { type: 'tool_result', content: [{ type: 'text', text: 'secret work' }] }, 'It stretches.'),
        human('Make a page of it'), ai(uses('Write', { file_path: '/tmp/a/rope.html', content: '<title>Ropes</title><style>b{}</style><h1>Nylon</h1>' }), uses('Write', { file_path: '/tmp/a/notes.txt', content: 'only for itself' }), uses('Edit', { file_path: '/tmp/a/rope.html', old_string: 'Nylon', new_string: 'Nylon and $& tar' }), uses('Artifact', { file_path: '/tmp/a/rope.html' }), 'Here it is.')),
      tar: talk('Tar', human('What is tar?'), ai('Sticky.', uses('artifacts', { command: 'create', id: 'a', title: 'Tar list', content: 'pine\nbirch' }), uses('artifacts', { command: 'update', id: 'a', old_str: 'birch', new_str: 'beech' }))),
    } as Record<string, object>,
    list: [{ uuid: 'tar', at: 50 }, { uuid: 'boats', at: 40, is_starred: true, project: { uuid: 'p1', name: 'Harbour' } }] as { uuid: string; at: number; [k: string]: unknown }[],
    projects: [{ uuid: 'p1', name: 'Harbour', description: 'All about our harbour', prompt_template: 'Answer in one sentence', docs_count: 1, files_count: 1, updated_at: date(5), creator: { full_name: 'Ana Li' } }, { uuid: 'p0', name: 'How to use Claude', is_starter_project: true }] as { uuid: string; [k: string]: unknown }[],
  }
  const s = service((a: Asked) => {
    const p = a.url.pathname, q = a.url.searchParams
    if (o.guarded) return guard()
    if (!o.signed) return Response.json({ type: 'error', error: { type: 'permission_error' } }, { status: 403 })
    if (p === '/api/organizations') return o.orgs
    if (p === '/api/account') return o.account ? { uuid: 'me-1', email_address: 'me@acme.example' } : undefined
    const [, org, rest] = /^\/api\/organizations\/(\w+)\/(.+)$/.exec(p) ?? []
    if (org !== 'home') return Response.json({}, { status: 403 })
    const all = [...o.list].sort((a, b) => b.at - a.at).map(({ at, ...x }) => ({ name: (o.chats[x.uuid] as { name: string } | undefined)?.name ?? x.uuid, created_at: date(0), updated_at: date(at), ...x })), from = Number(q.get('offset')), limit = Number(q.get('limit'))
    if (rest === 'chat_conversations_v2') return o.newer ? { data: all.slice(from, from + limit), has_more: all.length > from + limit } : undefined
    if (rest === 'chat_conversations') return all.slice(from, from + limit)
    if (rest === 'projects_v2') return { data: o.projects, pagination: { has_more: false } }
    if (rest === 'projects/p1/docs') return [{ uuid: 'd1', file_name: 'glossary.md', content: 'x' }]
    if (rest === 'projects/p1/files') return [{ file_uuid: 'f1', file_name: 'map.pdf' }]
    if (rest === 'files/pier/contents') return picture()
    return o.chats[/^chat_conversations\/(\w+)$/.exec(rest ?? '')?.[1] ?? '']
  })
  const inside = page('https://claude.ai', s.fetch), shelf = new Shelf()
  const read = async (more: object = {}) => { s.asked.length = 0; await shelf.read(claude, s.fetch, { window: inside.window, ...more }); return s.asked.map(a => a.url.pathname.replace(/^\/api\/organizations\/home\//, '')) }
  return Object.assign(o, s, { inside, shelf, read, later() { const c = JSON.parse(shelf.cursor); c.at.looked = 1; c.at.asked = 1; shelf.cursor = JSON.stringify(c) } })
}

test('knows who is signed in, and when nobody is', async () => {
  const w = world(), who = () => claude.who(new Web(w.fetch, 0, undefined, w.inside.window), '', NOBODY)
  assert.deepEqual(await who(), { name: 'me@acme.example', me: 'me-1' })
  w.account = false
  assert.deepEqual(await who(), { name: 'Mine', me: '' })
  w.signed = false
  await assert.rejects(who())
  await assert.rejects(w.read(), /sign-in has ended/)
})

test('reads conversations with artifacts, pasted texts, pictures and projects', async () => {
  const w = world(), s = w.shelf
  await w.read()
  assert.deepEqual([s.warnings, [...s.items.keys()]], [[], ['project:p1', 'tar', 'boats']])
  const b = s.item('boats')
  assert.deepEqual([b.kind, b.title, b.place, b.author, b.starred, b.url], ['session', 'Boats', 'Harbour', 'Claude', true, 'https://claude.ai/chat/boats'])
  assert.equal(s.text('boats'), [
    'Me: Which rope?\n\nPasted text:\nA long text that was pasted\n\nFiles: plan.pdf', 'Our pier.png', 'Claude: Nylon.\n\nIt stretches.', 'Me: Make a page of it', 'Claude: Here it is.\n\nRopes:\nNylon and $& tar',
  ].join('\n'))
  assert.equal(s.text('tar'), 'Me: What is tar?\nClaude: Sticky.\n\nTar list:\npine\nbeech')
  const p = s.item('project:p1')
  assert.deepEqual([p.kind, p.title, p.author, s.text('project:p1')], ['note', 'Harbour', 'Ana Li', 'All about our harbour\n\nInstructions:\nAnswer in one sentence\n\nDocuments: glossary.md, map.pdf'])
  assert.ok(w.asked.every(a => a.method === 'GET' && a.url.host === 'claude.ai'))
  assert.deepEqual([...new Set(w.inside.opened)], ['https://claude.ai/robots.txt'])
})

test('asks only for what changed, and takes out what Claude no longer has', async () => {
  const w = world(), s = w.shelf
  await w.read()
  assert.deepEqual([await w.read(), s.put], [['/api/organizations', 'chat_conversations_v2'], []])
  w.chats.tar = talk('Tar', human('What is tar?'), ai('Resin.'))
  w.list[0]!.at = 60
  assert.deepEqual([(await w.read()).at(-1), s.put, s.text('tar')], ['chat_conversations/tar', ['tar'], 'Me: What is tar?\nClaude: Resin.'])
  w.list.pop(); w.projects = []; delete w.chats.boats
  w.later()
  await w.read()
  assert.deepEqual([s.gone.sort(), [...s.items.keys()]], [['boats', 'project:p1'], ['tar']])
})

test('goes through a long list, also in its older form', async () => {
  for (const newer of [true, false]) {
    const w = world()
    w.newer = newer
    w.list = Array.from({ length: 120 }, (_, n) => ({ uuid: `c${n}`, at: n }))
    for (const c of w.list) w.chats[c.uuid] = talk(`Talk ${c.uuid}`, human('Hello'), ai('Hi'))
    await w.read()
    assert.deepEqual([[...w.shelf.items.values()].filter(i => i.kind === 'session').length, w.shelf.put[1], w.shelf.warnings], [120, 'c119', []])
  }
})

test('says which step went wrong, and nothing of what was there', async () => {
  const w = world()
  w.chats.tar = { name: 'Tar' }
  await w.read()
  assert.deepEqual(w.shelf.warnings, ['One conversation with Claude could not be read. Claude answered in a form Crowler does not know (a conversation). It may have changed: a newer version of Crowler may help.'])
  w.guarded = true
  await assert.rejects(w.read(), /Claude first wants to see that a person is there/)
})
