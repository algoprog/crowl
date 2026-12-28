import assert from 'node:assert/strict'
import { test } from 'node:test'
import { teamsHome, teamsWork } from '../../src/main/accounts/readers/teams'
import { Web } from '../../src/main/accounts/web'
import { Shelf } from './kit'
import { CLIENT, ME, kept } from './worlds/microsoft'
import { ANA, BO, GROUP, MEET, MIN, NOW, QUIET, SHIP, TWO, acme, ago, home, said } from './worlds/teams'

const NOBODY = { server: '', address: '' }

test('knows who is signed in, and when nobody is', async () => {
  const a = acme(), who = () => teamsWork.who(new Web(a.fetch, 0, undefined, a.window), '', NOBODY)
  assert.deepEqual(await who(), { name: 'Me Myself on Teams', me: 'me@acme.example' })
  a.pages.at['teams.cloud.microsoft'] = {}
  assert.equal(await who(), null)
})

test('uses the sign-in as the page keeps it: open, sealed, renewed, renewed in a frame, or ended', async () => {
  const a = acme(), host = 'teams.cloud.microsoft', who = async () => { await new Shelf().read(teamsWork, a.fetch, { window: a.window }); return true }
  const bearer = () => a.asked.findLast(x => x.url.pathname.endsWith('/authz'))!.headers.authorization
  // the token for chats alone: another is asked for the list of teams
  const renewed = () => a.pages.asked.filter(x => x.form.scope?.includes('spaces.skype'))
  await a.pages.seal(host)
  assert.ok(await who())
  assert.deepEqual([bearer(), renewed().length], ['Bearer token-kept', 0])
  // the key to it is gone
  a.pages.cookie = ''
  await assert.rejects(who(), /did not let Crowler renew the sign-in \(sealed\)/)

  a.pages.at[host] = kept('https://api.spaces.skype.com/.default', { minutes: 2 })
  assert.ok(await who())
  assert.equal(bearer(), 'Bearer token-refresh_token')
  assert.deepEqual([renewed()[0]!.form.client_id, renewed()[0]!.form.scope], [CLIENT, 'https://api.spaces.skype.com/.default openid profile offline_access'])
  assert.equal(a.pages.frames, 0)

  a.pages.renews = false
  assert.ok(await who())
  assert.deepEqual([bearer(), a.pages.frames], ['Bearer token-authorization_code', 2])
  a.pages.silently = 'login_required'
  await assert.rejects(who(), /sign-in has ended/)
})

test('reads talks, groups, meetings and channels, with pictures and names of files', async () => {
  const a = acme(), s = new Shelf()
  a.world.slow = 1
  await s.read(teamsWork, a.fetch, { window: a.window })
  assert.deepEqual(s.warnings, [])
  const first = s.item(`${TWO}:${ago(3000)}`)
  assert.deepEqual([first.title, first.place, first.kind, first.author, first.people], ['Ana Li', 'Chats', 'message', 'Ana Li', ['Ana Li']])
  assert.equal(s.text(first.id), 'Ana Li: Who has the map of the harbour?\nMe: Bo & the captain')
  assert.ok(first.url!.startsWith(`https://teams.cloud.microsoft/l/message/${encodeURIComponent(TWO)}/${ago(3000)}?tenantId=`))
  const pier = s.item(`${TWO}:${ago(30)}`)
  assert.deepEqual(pier.parts!.map(p => [p.picture, p.text]), [[undefined, 'Ana Li: The old pier\nAna Li: plan.pdf'], ['0-pier.png', 'Ana Li sent a picture']])
  const f = s.item('file:F1')
  assert.deepEqual([f.title, f.kind, f.url, f.place, f.author], ['plan.pdf', 'file', 'https://acme.sharepoint.example/plan.pdf', 'Chats / Ana Li', 'Ana Li'])
  assert.deepEqual([s.item(`${GROUP}:${ago(40)}`).title, s.item(`${MEET}:${ago(20)}`).title, s.item(`${MEET}:${ago(20)}`).place, s.item(`48:notes:${ago(15)}`).title], ['Bo Kim, Cy New', 'Tide planning', 'Meetings', 'Notes to self'])
  const post = s.item(`${SHIP}/${ago(5000)}:${ago(5000)}`)
  assert.deepEqual([post.title, post.place, s.text(post.id)], ['Ships', 'Harbour', 'Bo Kim: Sunday\nPlan for Sunday?\nMe: At ten, by the clock tower.'])
  assert.ok(post.url!.includes(`groupId=g1&parentMessageId=${ago(5000)}`))
  assert.equal(s.text(`${SHIP}/${ago(50)}:${ago(50)}`), 'Weather: Storm warning\nForce\n9')
  // a channel that is not among the chats is found through its team
  assert.equal(s.item(`${QUIET}/${ago(9000)}:${ago(9000)}`).title, 'Archive')
  assert.equal(s.items.size, 9)
  // nothing is asked that could be seen by others or change something, and nothing of a stranger's
  assert.ok(a.asked.every(x => (x.method === 'GET' || /\/(authz|fetchShortProfile)$/.test(x.url.pathname)) && !/presence|consumptionhorizon|properties\?|endpoints/i.test(x.url.href.split('view=')[0]!) && !x.url.host.endsWith('.example')))
})

test('asks only where something is new, and follows what is changed or deleted', async () => {
  const a = acme(), s = new Shelf(), again = async () => { a.asked.length = 0; await s.read(teamsWork, a.fetch, { window: a.window }); return a.asks() }
  const later = (id: string) => { const c = JSON.parse(s.cursor); c.at.chats[id].looked = 0; s.cursor = JSON.stringify(c) }
  await again()
  assert.deepEqual([await again(), s.put], [[], []])

  a.world.said[TWO]!.push(said(1, ME, '<p>Take the small boat.</p>'))
  assert.deepEqual([await again(), s.put], [[TWO], [`${TWO}:${ago(30)}`]])
  assert.ok(s.text(`${TWO}:${ago(30)}`).includes('plan.pdf\nMe: Take the small boat.'))

  // an answer to an old post
  a.world.said[SHIP]!.push(said(2, ANA, '<p>I bring the bread.</p>', { conversationLink: `https://x.example/v1/x;messageid=${ago(5000)}`, rootMessageId: ago(5000) }))
  assert.deepEqual([(await again()).at(-1), s.put.length], [`${SHIP};messageid=${ago(5000)}`, 1])
  assert.ok(s.text(`${SHIP}/${ago(5000)}:${ago(5000)}`).includes('clock tower.'))
  assert.ok([...s.items.keys()].some(k => k.startsWith(`${SHIP}/${ago(5000)}:`) && s.text(k).includes('Ana Li: I bring the bread.')))

  // hours later, what was said in the last days is looked at again: one message was changed, and one deleted
  const m = a.world.said[TWO]!
  Object.assign(m[2]!, { properties: { deletetime: NOW }, content: '' })
  Object.assign(m[0]!, { content: '<p>Who has the chart?</p>', version: String(NOW) })
  later(TWO)
  await again()
  assert.ok(!s.items.has(`${TWO}:${ago(30)}`) && s.text(`${TWO}:${ago(29)}`).startsWith('Ana Li: plan.pdf\nMe: Take'))
  assert.ok(s.text(`${TWO}:${ago(3000)}`).startsWith('Ana Li: Who has the chart?'))

  // a post is deleted: the item goes too
  later(SHIP)
  Object.assign(a.world.said[SHIP]![2]!, { properties: { deletetime: NOW }, version: String(NOW + MIN), content: '' })
  await again()
  assert.ok(!s.items.has(`${SHIP}/${ago(50)}:${ago(50)}`))
})

test('leaves out what the user does not want, and goes on when a part is refused', async () => {
  const a = acme(), s = new Shelf()
  await s.read(teamsWork, a.fetch, { window: a.window, account: { keep: ['Harbour'] } })
  assert.ok(s.put.length === 3 && s.put.every(k => k.startsWith(SHIP) || k.startsWith(QUIET)))
  await s.read(teamsWork, a.fetch, { window: a.window, account: { skip: ['Ana Li', 'Harbour'], days: 1 } })
  assert.deepEqual(s.put.sort(), [`${GROUP}:${ago(40)}`, `${MEET}:${ago(20)}`, `48:notes:${ago(15)}`].sort())

  const b = acme(), t = new Shelf()
  b.world.teams = false
  b.world.chats['19:left@thread.v2'] = { threadType: 'chat', topic: 'Left' }
  b.world.said['19:left@thread.v2'] = [said(5, BO, 'x')]
  await t.read(teamsWork, async (url, init) => (url.includes('left') && url.includes('/messages') ? new Response('', { status: 404 }) : b.fetch(url, init)), { window: b.window })
  assert.equal(t.warnings.length, 2)
  assert.match(t.warnings.join(' '), /list of your teams could not be read.*1 of 6 chats could not be read/)
  // without the list, a channel has the name it goes by among the chats
  assert.equal(t.item(`${SHIP}/${ago(5000)}:${ago(5000)}`).title, 'General')
  assert.ok(t.item(`${TWO}:${ago(3000)}`).people!.includes('Ana Li') && ANA)
})

test('says which part has changed its form, without what was in it', async () => {
  const a = acme(), s = new Shelf()
  await assert.rejects(s.read(teamsWork, async (url, init) => (url.includes('/conversations?') ? Response.json({ chats: [{ secret: 'x' }] }) : a.fetch(url, init)), { window: a.window }), /^Error: Microsoft Teams answered in a form Crowler does not know \(chats\)\./)
})

test('reads a personal account, also when its pictures are refused', async () => {
  const a = home(), s = new Shelf()
  assert.deepEqual(await teamsHome.who(new Web(a.fetch, 0, undefined, a.window), '', NOBODY), { name: 'Me Myself on Teams', me: 'me@acme.example' })
  await s.read(teamsHome, a.fetch, { window: a.window })
  const i = s.item(`${a.DI}:${ago(20)}`)
  assert.deepEqual([i.title, i.people, s.text(i.id)], ['Di Ro', ['Di Ro'], 'Di Ro: cat.jpg\nMe: So fluffy'])
  // a token near its end is renewed with what was asked for the last time
  a.pages.at['teams.live.com'] = kept('service::auth.fl.teams.microsoft.com::MBI_SSL', { tenant: '9188040d-6c67-4c5b-b112-36a304b66dad', minutes: 1 })
  await s.read(teamsHome, a.fetch, { window: a.window })
  assert.equal(a.asked.findLast(x => x.url.pathname.endsWith('/authz/consumer'))!.headers.authorization, 'Bearer token-refresh_token')
  assert.equal(a.pages.asked[0]!.form.scope, 'service::auth.fl.teams.microsoft.com::MBI_SSL openid profile offline_access')
})
