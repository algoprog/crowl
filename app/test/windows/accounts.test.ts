import assert from 'node:assert/strict'
import { test } from 'node:test'
import { acme, ago } from '../accounts/worlds/slack'
import { Crowler, html, press, standIn, until, wait } from './kit'

test('an account signed in to in its window is read, found, and taken out again', async () => {
  const a = acme(), kept = JSON.stringify({ teams: a.teams })
  const page = html(`<h1>Slack, made up</h1><button onclick="fetch('/enter', { method: 'POST' }).then(() => { localStorage.setItem('localConfig_v2', ${JSON.stringify(kept).replaceAll('"', '&quot;')}); location.reload() })">Sign in</button>`)
  let without = 0
  const s = await standIn(['slack.com', '*.slack.com'], q => {
    if (q.url.host === 'app.slack.com' && q.url.pathname === '/client') return page.clone()
    if (q.url.pathname === '/enter') return new Response('', { headers: { 'set-cookie': 'd=xoxd-made-up; Domain=.slack.com; Path=/; Secure; HttpOnly' } })
    if (q.url.pathname === '/robots.txt') return new Response('User-agent: *\n')
    if (!/^(acme|files)\.slack\.com$/.test(q.url.host)) return undefined
    if (!/\bd=xoxd-made-up\b/.test(q.headers.cookie ?? '')) { without++; return new Response('', { status: 403 }) }
    return a.answer(q)
  })
  const c = await Crowler.start({ args: s.args })
  try {
    const p = await c.settings('accounts')
    await p.until('document.querySelector(".tiles button")')
    await press(p, 'Slack')
    const view = await c.page('app.slack.com/client'), bar = await c.page('signin.html')
    await bar.until('/app\\.slack\\.com/.test(document.body.innerText)')
    await wait(1500)
    assert.equal((await c.api<{ accounts: unknown[] }>('/v1/settings')).accounts.length, 0)
    await view.run('document.querySelector("button").click()')
    const [mine] = await until('the account', async () => { const { accounts } = await c.api<{ accounts: { id: string; service: string; name: string }[] }>('/v1/settings'); return accounts.length && accounts })
    assert.deepEqual([mine!.service, mine!.name], ['slack', 'Acme'])

    const hit = await until('a message', async () => (await c.find('map of the harbour'))[0])
    assert.deepEqual([hit.item.title, hit.item.source, hit.item.kind], ['#general', `slack:${mine!.id}`, 'message'])
    assert.equal(hit.item.open, `https://acme.slack.com/archives/C1/p${ago(3000).replace('.', '')}`)
    assert.equal((await until('a picture', async () => (await c.find('old pier', { filter: { kinds: ['message'] } }))[0])).item.title, '#general')
    assert.equal(without, 0)

    await p.until('document.querySelector(".set .more")')
    await press(p, 'More about Slack, Acme')
    await wait(200)
    await press(p, 'Take out of Crowler')
    await wait(200)
    await press(p, 'Take out it and')
    await until('it to be gone', async () => (await c.api<{ accounts: unknown[] }>('/v1/settings')).accounts.length === 0 && (await c.find('map of the harbour')).length === 0)
  } catch (e) { console.log(c.said.slice(-3000)); throw e } finally { await c.end(); s.end() }
})
