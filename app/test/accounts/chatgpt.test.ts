import assert from 'node:assert/strict'
import { test } from 'node:test'
import { chatgpt, told } from '../../src/main/accounts/readers/chatgpt'
import { Web } from '../../src/main/accounts/web'
import { type Asked, Shelf, picture, service } from './kit'
import { guard, page } from './worlds/page'

const T = Date.parse('2026-05-04T10:00:00Z') / 1000, NOBODY = { server: '', address: '' }
const says = (role: string, text: unknown, more: object = {}) => ({ role, parts: [text].flat(), more })
/** A conversation as ChatGPT keeps it: a tree, of which one branch is shown. */
function tree(title: string, said: ReturnType<typeof says>[]) {
  const mapping: Record<string, object> = { root: { parent: null, children: ['m0'], message: null } }
  said.forEach(({ role, parts, more }, n) => {
    const { recipient = 'all', type = parts.some(p => typeof p === 'object') ? 'multimodal_text' : 'text', ...metadata } = more as { recipient?: string; type?: string }
    mapping[`m${n}`] = { parent: n ? `m${n - 1}` : 'root', children: [`m${n + 1}`], message: { id: `m${n}`, author: { role }, create_time: T + n, recipient, content: { content_type: type, parts }, metadata } }
  })
  return { title, current_node: `m${said.length - 1}`, mapping }
}
const shows = (id: string) => ({ content_type: 'image_asset_pointer', asset_pointer: `sediment://${id}` })

function world() {
  const boats = tree('Boats', [
    says('system', 'You are ChatGPT'), says('user', 'About the user', { type: 'user_editable_context' }), says('user', ['Which rope for a boat?', shows('file_pier')], { attachments: [{ id: 'file_pier', name: 'Our pier.png', mime_type: 'image/png' }, { id: 'file_plan', name: 'plan.pdf', mime_type: 'application/pdf' }] }),
    says('assistant', 'thinking aloud', { is_thinking_preamble_message: true }), says('assistant', 'ls', { recipient: 'container.exec' }), says('tool', 'secret work'), says('assistant', 'Nylon.<Cite refs={["turn0search1"]}/> \ue200cite\ue202turn0search0\ue201It stretches.'),
    says('assistant', JSON.stringify({ name: 'List', type: 'document', content: 'rope' }), { recipient: 'canmore.create_textdoc' }), says('assistant', JSON.stringify({ updates: [{ pattern: '.*', multiple: false, replacement: 'rope and tar' }] }), { recipient: 'canmore.update_textdoc' }),
    says('user', 'Draw it'), says('tool', [shows('file_drawn')], { image_gen_title: 'A boat with rope' }), says('assistant', '<WritingBlock id="7" variant="document">Old words</WritingBlock>', { writing_blocks: { 7: { content: 'Words the user changed' } } }),
  ])
  Object.assign(boats.mapping, { other: { parent: 'm2', children: [], message: { id: 'other', author: { role: 'assistant' }, recipient: 'all', content: { content_type: 'text', parts: ['Another answer, not shown'] } } } })
  const o = {
    token: 'made-up-token' as string | null, account: { id: 'acc', structure: 'personal' } as object, guarded: false, odd: false, busy: 0,
    chats: { boats, tar: tree('Tar', [says('user', 'What is tar?'), says('assistant', 'Sticky.')]), old: tree('Old', [says('user', 'Hello'), says('assistant', 'Hi')]), club: tree('Club', [says('user', 'Rules?'), says('assistant', 'Few.')]) } as Record<string, object>,
    list: [{ id: 'tar', at: 50, gizmo_id: 'g-tar' }, { id: 'boats', at: 40, gizmo_id: 'g-p-1', is_starred: true }] as { id: string; at: number; [k: string]: unknown }[], archived: [{ id: 'old', at: 3 }] as { id: string; at: number; [k: string]: unknown }[], club: [{ id: 'club', at: 30 }] as { id: string; at: number }[],
  }
  const listed = (all: typeof o.list) => [...all].sort((a, b) => b.at - a.at).map(({ at, ...x }) => ({ title: (o.chats[x.id] as { title: string }).title, create_time: '2026-05-04T10:00:00Z', update_time: new Date((T + at) * 1000).toISOString(), ...x }))
  const s = service((a: Asked) => {
    const p = a.url.pathname, q = a.url.searchParams
    if (a.url.host === 'files.oaiusercontent.com') return a.headers.authorization ? new Response('', { status: 400 }) : picture()
    if (o.guarded) return guard()
    if (p === '/api/auth/session') return o.token ? { accessToken: o.token, user: { id: 'user-1', name: 'Me Myself', email: 'me@acme.example' }, account: o.account } : {}
    if (a.headers.authorization !== `Bearer ${o.token}`) return { items: [], total: 0 }
    if (o.busy > 0 && /conversation\//.test(p)) { o.busy--; return new Response('', { status: 429, headers: { 'retry-after': '900' } }) }
    if (p === '/backend-api/conversations') { const from = Number(q.get('offset')); return { items: o.odd ? undefined : listed(q.get('is_archived') ? o.archived : o.list).slice(from, from + 100), total: 1 } }
    if (p === '/backend-api/gizmos/snorlax/sidebar') return { items: [{ gizmo: { gizmo: { id: 'g-p-1', display: { name: 'Harbour' } } }, conversations: { items: listed(o.club) } }], cursor: null }
    if (p === '/backend-api/gizmos/g-tar') return { gizmo: { id: 'g-tar', display: { name: 'Tar expert' } } }
    if (p === '/backend-api/gizmos/g-p-1/conversations') return { items: listed(o.club), cursor: null }
    const file = /^\/backend-api\/files\/download\/(\w+)$/.exec(p)?.[1]
    if (file) return { status: 'success', download_url: `https://files.oaiusercontent.com/${file}?sig=x` }
    const chat = /^\/backend-api\/conversation\/(\w+)$/.exec(p)?.[1]
    return chat ? o.chats[chat] : undefined
  })
  const inside = page('https://chatgpt.com', s.fetch), shelf = new Shelf()
  const read = async (more: object = {}) => { s.asked.length = 0; await shelf.read(chatgpt, s.fetch, { window: inside.window, ...more }); return s.asked.map(a => a.url.pathname.replace(/^\/backend-api\//, '')) }
  return Object.assign(o, s, { inside, shelf, read, later() { const c = JSON.parse(shelf.cursor); c.at.looked = 1; shelf.cursor = JSON.stringify(c) } })
}

test('knows who is signed in, and when nobody is', async () => {
  const w = world(), who = () => chatgpt.who(new Web(w.fetch, 0, undefined, w.inside.window), '', NOBODY)
  assert.deepEqual(await who(), { name: 'me@acme.example', me: 'user-1' })
  w.account = { id: 'acc-2', structure: 'workspace', planType: 'team' }
  assert.deepEqual(await who(), { name: 'me@acme.example (team)', me: 'user-1 acc-2' })
  w.token = null
  assert.equal(await who(), null)
  await assert.rejects(w.read(), /sign-in has ended/)
})

test('reads conversations of all lists, with projects, GPTs, pictures and canvases', async () => {
  const w = world(), s = w.shelf
  await w.read()
  assert.deepEqual([s.warnings, [...s.items.keys()]], [[], ['tar', 'boats', 'club', 'old']])
  const b = s.item('boats')
  assert.deepEqual([b.kind, b.title, b.place, b.author, b.starred, b.url, b.modified], ['session', 'Boats', 'Harbour', 'ChatGPT', true, 'https://chatgpt.com/c/boats', (T + 10) * 1000])
  assert.equal(s.text('boats'), [
    'Me: Which rope for a boat?\nFiles: plan.pdf', 'Our pier.png', 'ChatGPT: Nylon. It stretches.\n\nList:\nrope and tar', 'Me: Draw it', 'ChatGPT: Words the user changed', 'A boat with rope',
  ].join('\n'))
  assert.deepEqual([...s.pictures.keys()], ['file_pier', 'file_drawn'])
  assert.deepEqual([s.item('tar').place, s.item('club').place, s.item('old').place], ['Tar expert', 'Harbour', 'ChatGPT'])
  // it only ever reads, and the token goes nowhere else
  assert.ok(w.asked.every(a => a.method === 'GET'))
  assert.ok(w.asked.every(a => a.url.host === 'chatgpt.com' || !a.headers.authorization))
  assert.deepEqual([...new Set(w.inside.opened)], ['https://chatgpt.com/robots.txt'])
})

test('asks only for what changed, and takes out what ChatGPT no longer has', async () => {
  const w = world(), s = w.shelf
  await w.read()
  assert.deepEqual([await w.read(), s.put], [['/api/auth/session', 'gizmos/snorlax/sidebar', 'conversations', 'conversations'], []])
  w.chats.tar = tree('Tar', [says('user', 'What is tar?'), says('assistant', 'Sticky.'), says('user', 'Why?'), says('assistant', 'Resin.')])
  w.list[0]!.at = 60
  assert.deepEqual([(await w.read()).filter(p => p.startsWith('conversation/')), s.put], [['conversation/tar'], ['tar']])
  // missing from a list alone does not mean it is gone
  w.list.pop(); w.archived.pop(); delete w.chats.old
  w.later()
  await w.read()
  assert.deepEqual([s.gone, s.items.has('boats')], [['old'], true])
})

test('goes on where it stopped when ChatGPT wants a pause', async () => {
  const w = world(), s = w.shelf
  w.busy = 1
  await w.read()
  assert.deepEqual([s.done, s.items.size, s.warnings], ['part', 0, ['chatgpt.com asks for a longer pause. Crowler goes on later.']])
  await w.read()
  assert.equal(s.items.size, 4)
})

test('says which step went wrong, and nothing of what was there', async () => {
  const w = world()
  w.odd = true
  await assert.rejects(w.read(), /ChatGPT answered in a form Crowler does not know \(the list of conversations\)/)
  w.odd = false
  w.chats.tar = { title: 'Tar' }
  await w.read()
  assert.deepEqual([w.shelf.warnings, w.shelf.items.size], [['One conversation with ChatGPT could not be read. ChatGPT answered in a form Crowler does not know (a conversation). It may have changed: a newer version of Crowler may help.'], 3])
  w.guarded = true
  await assert.rejects(w.read(), /ChatGPT first wants to see that a person is there/)
  const empty = world()
  empty.list = []; empty.archived = []; empty.club = []
  await empty.read()
  assert.match(empty.shelf.warnings.join(), /ChatGPT showed no conversations/)
})

test('reads only what the user wants', async () => {
  const w = world()
  await w.read({ account: { keep: ['Harbour'] } })
  assert.deepEqual([...w.shelf.items.keys()], ['boats', 'club'])
})

test('takes a spoken message, and a branch without an end', () => {
  const v = { title: null, mapping: { a: { parent: null, children: ['b'], message: { id: 'a', author: { role: 'user' }, content: { content_type: 'multimodal_text', parts: [{ content_type: 'audio_transcription', text: 'Spoken' }, { content_type: 'audio_asset_pointer' }] } } }, b: { parent: 'a', children: [], message: null } } }
  assert.deepEqual(told(v).turns.map(t => [t.who, t.text]), [['me', 'Spoken']])
})
