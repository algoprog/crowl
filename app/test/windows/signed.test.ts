import assert from 'node:assert/strict'
import { test } from 'node:test'
import type { Asked } from '../accounts/kit'
import { kept } from '../accounts/worlds/microsoft'
import { acme as notion, no } from '../accounts/worlds/notion-window'
import { acme as teams } from '../accounts/worlds/teams'
import { Crowler, html, press, standIn, until, wait } from './kit'

// Three ways a service keeps its sign-in: in its page (Teams), in cookies (Notion), and in cookies that only count
// for its own page (ChatGPT). One app for all, as each start shows on the screen.

const button = (does: string) => html(`<h1>Made up</h1><button onclick="${does.replaceAll('"', '&quot;')}">Sign in</button>`)
const cookie = (s: string) => new Response('', { headers: { 'set-cookie': `${s}; Path=/; Secure; HttpOnly` } })
const has = (q: Asked, s: string) => (q.headers.cookie ?? '').includes(s)

test('services are read with what their window keeps, and their apps are not opened again', async () => {
  const t = teams(), n = notion(), asked: string[] = [], strange: string[] = []
  const signs = Object.entries(kept('https://api.spaces.skype.com/.default')).map(([k, v]) => `localStorage.setItem(${JSON.stringify(k)}, ${JSON.stringify(JSON.stringify(v))})`).join(';')
  const chat = { title: 'Knots', current_node: 'b', mapping: { a: { parent: null, message: { id: 'a', author: { role: 'user' }, create_time: 1.7e9, content: { content_type: 'text', parts: ['Which knot holds a barge?'] } } }, b: { parent: 'a', children: [], message: { id: 'b', author: { role: 'assistant' }, create_time: 1.7e9, content: { content_type: 'text', parts: ['A bowline.'] } } } } }

  const s = await standIn(['teams.microsoft.com', 'teams.cloud.microsoft', '*.skype.com', '*.notion.com', '*.notion.so', 'chatgpt.com', '*.example'], q => {
    const at = q.url.pathname, host = q.url.host
    asked.push(`${q.method} ${host}${at}`)
    if (at === '/robots.txt') return new Response('User-agent: *\n')
    // Crowler looks for the icon of its tile there. It opens no page for that.
    if (at === '/') return html('')
    if (at === '/favicon.ico') return undefined
    if (at === '/v2/') return host === 'teams.microsoft.com' ? new Response('', { status: 302, headers: { location: 'https://teams.cloud.microsoft/v2/' } }) : button(signs)
    if (/teams\.cloud\.microsoft$|skype\.com$/.test(host)) return t.answer(q)

    if (host === 'app.notion.com' && at === '/login') return button("fetch('/enter', { method: 'POST' })")
    if (host === 'app.notion.com' && at === '/enter') return cookie('token_v2=made-up; Domain=app.notion.com')
    if (host === 'file.notion.com') return n.answer(q)
    if (host === 'app.notion.com') return has(q, 'token_v2=made-up') ? n.answer(q) : new Response('', { status: 401 })

    if (host === 'chatgpt.com') {
      if (at === '/auth/login') return button("fetch('/enter', { method: 'POST' })")
      if (at === '/enter') return cookie('session=made-up; SameSite=Lax')
      // lets in only what a page of its own asks
      if (q.headers['sec-fetch-site'] !== 'same-origin') { strange.push(at); return html('A person?', { 'cf-mitigated': 'challenge' }) }
      if (at === '/api/auth/session') return has(q, 'session=made-up') ? { accessToken: 'made-up-token', user: { id: 'u', email: 'me@acme.example' } } : {}
      if (q.headers.authorization !== 'Bearer made-up-token') return { items: [], total: 0 }
      if (at === '/backend-api/conversations') return { items: q.url.searchParams.get('is_archived') ? [] : [{ id: 'k', title: 'Knots', update_time: '2026-05-04T10:00:00Z' }] }
      return at === '/backend-api/conversation/k' ? chat : { items: [], cursor: null }
    }
    strange.push(host)
  })
  const c = await Crowler.start({ args: s.args })
  try {
    const p = await c.settings('accounts')
    for (const [name, start, id] of [['Microsoft Teams', 'teams.cloud.microsoft/v2/', 'teams'], ['Notion, without a key', 'app.notion.com/login', 'notion-window'], ['ChatGPT', 'chatgpt.com/auth/login', 'chatgpt']] as const) {
      const tile = `[...document.querySelectorAll('.tiles button:not(:disabled)')].find(b => b.querySelector('b').innerText === ${JSON.stringify(name)})`
      await p.until(tile)
      await p.run(`${tile}.click()`)
      // its terms forbid it: the user hears that first
      if (id === 'chatgpt') { await wait(200); await press(p, 'Sign in anyway') }
      const view = await c.page(start)
      await view.until('document.querySelector("button")')
      await wait(2000)
      await view.run('document.querySelector("button").click()')
      await until(`the account of ${name}`, async () => (await c.api<{ accounts: { service: string }[] }>('/v1/settings')).accounts.some(a => a.service === id))
    }
    const { accounts } = await c.api<{ accounts: { service: string; name: string }[] }>('/v1/settings')
    assert.deepEqual(accounts.map(a => [a.service, a.name]), [['teams', 'Me Myself on Teams'], ['notion-window', 'Acme'], ['chatgpt', 'me@acme.example']])

    const found = (what: string, from: string, open = '') => until(`“${what}”`, async () => (await c.find(what)).find(h => h.item.source.startsWith(from) && h.item.open.startsWith(open)), 90_000)
    // the page that names the one about ropes may come first
    const ropes = `https://app.notion.com/${no('sub').replaceAll('-', '')}`
    const [talk, note, session] = await Promise.all([found('map of the harbour', 'teams:'), found('rope', 'notion-window:', ropes), found('which knot holds a barge', 'chatgpt:')])
    assert.deepEqual([talk.item.kind, note.item.kind, session.item.kind, session.item.title, session.item.open], ['message', 'note', 'session', 'Knots', 'https://chatgpt.com/c/k'])
    await found('storm warning', 'teams:')
    // the app itself was there for the sign-in and never again: out of sight it would say that the user is at their desk
    assert.deepEqual(asked.filter(a => a.endsWith('/v2/')), ['GET teams.microsoft.com/v2/', 'GET teams.cloud.microsoft/v2/'])
    assert.ok(asked.lastIndexOf('GET teams.cloud.microsoft/robots.txt') > asked.lastIndexOf('GET teams.cloud.microsoft/v2/'))
    assert.deepEqual(strange, [])
  } catch (e) { console.log(c.said.slice(-3000), '\n', asked.slice(-30).join('\n')); throw e } finally { await c.end(); s.end() }
})
