import { createServer } from 'node:http'
import type { AddressInfo } from 'node:net'
import type { Asked } from '../accounts/kit'
import { html, standIn } from './kit'

export interface Found { title: string; url: string; says: string; /** "Mar 3, 2026" */ day?: string }
export interface Others {
  /** What the app is started with to be led here. */
  args: string[]; env: Record<string, string>
  /** Who was asked for what: "google tides". */
  asked: string[]
  /** Whether each wants to know from a visitor first that they are a person. */
  asks: boolean
  /** Whether Google first asks a visitor about cookies, as it does in Europe, and what it was told. */
  cookies: boolean; said: string[]
  end(): void
}

const bare = (url: string) => url.replace(/^https:\/\//, '').replace(/\/$/, '').replaceAll('/', ' › ')
const question = (is: string) => `<h1>Are you a person?</h1><form ${is}><button type="button" onclick="document.cookie = 'person=1; path=/'; location.reload()">I am</button></form>`
const go = (to: string, more: Record<string, string> = {}) => new Response('', { status: 303, headers: { location: to, ...more } })

/** Stands in for Google, Brave and DuckDuckGo: for the pages on which they show what they find, as far as Crowler reads them.
 * `find` says which pages there are for some words. */
export async function others(find: (q: string) => Found[]): Promise<Others> {
  const links: string[] = []
  const link = (url: string) => links.push(url) - 1
  const visitor = (q: Asked) => (!o.asks || (q.headers.cookie ?? '').includes('person=1'))
  const google = (all: Found[]) => `<div id="rso">${all.map(p => `<div><a href="/goto?url=${link(p.url)}"><h3>${p.title}</h3><cite>https://${bare(p.url)}</cite></a><div data-sncf="1">${p.day ? `${p.day} — ` : ''}${p.says}</div></div>`).join('') || '<div></div>'}</div>`
  const brave = (all: Found[]) => `<main id="search-page">${all.map((p, n) => `<div data-pos="${n}" data-type="web"><a href="/go/v1#${link(p.url)}"><cite>${bare(p.url)}</cite><div class="title">${p.title}</div></a><div class="generic-snippet"><div class="content">${p.day ? `${p.day} - ` : ''}${p.says}</div></div></div>`).join('')}</main><script>localStorage.setItem('found', 'here')</script>`
  const duck = (all: Found[]) => all.map(p => `<div class="result"><a class="result__a" href="//duckduckgo.com/l/?uddg=${encodeURIComponent(p.url)}&amp;rut=a">${p.title}</a><a class="result__snippet" href="/x">${p.says}</a></div>`).join('') || '<div class="result"><span class="no-results">No results</span></div>'

  const s = await standIn(['www.google.com', 'consent.google.com', 'search.brave.com'], v => {
    const q = v.url.searchParams.get('q') ?? ''
    switch (v.url.host + v.url.pathname) {
      case 'www.google.com/search':
        if (o.cookies && !v.headers.cookie?.includes('cookies=')) return go(`https://consent.google.com/ml?continue=${encodeURIComponent(v.url.href)}`)
        o.asked.push(`google ${q}`)
        return html(visitor(v) ? google(find(q)) : question('id="captcha-form"'))
      case 'consent.google.com/ml':
        return html(['true', 'false'].map(no => `<form action="https://consent.google.com/save" method="post"><input type="hidden" name="continue" value="${v.url.searchParams.get('continue')}"><input type="hidden" name="set_eom" value="${no}"><button>${no === 'true' ? 'Alle ablehnen' : 'Alle akzeptieren'}</button></form>`).join(''))
      case 'consent.google.com/save':
        o.said.push(String(v.json.set_eom))
        return go(String(v.json.continue), { 'set-cookie': 'cookies=answered; Domain=google.com; Path=/; Secure' })
      // it leads on for everybody
      case 'www.google.com/goto': return go(links[Number(v.url.searchParams.get('url'))] ?? '/')
      case 'search.brave.com/search':
        o.asked.push(`brave ${q}`)
        return html(visitor(v) ? brave(find(q)) : question('class="captcha-wrapper"'))
      // and this one only for who has found it there
      case 'search.brave.com/go/v1':
        return html(`<p>Check this link before continuing</p><script>if (localStorage.getItem('found')) location.replace(${JSON.stringify(links)}[Number(location.hash.slice(1))])</script>`)
    }
  })
  // (Crowler's engine asks this one itself, where no name leads here)
  const plain = createServer((r, a) => {
    const url = new URL(r.url ?? '/', 'http://127.0.0.1'), q = url.searchParams.get('q') ?? ''
    if (url.pathname !== '/html/') { a.writeHead(404); a.end(); return }
    o.asked.push(`duckduckgo ${q}`)
    const ok = visitor({ headers: r.headers } as unknown as Asked)
    a.writeHead(ok ? 200 : 202, { 'content-type': 'text/html; charset=utf-8' })
    a.end(ok ? duck(find(q)) : question('id="challenge-form"'))
  })
  await new Promise<void>(go => plain.listen(0, '127.0.0.1', go))
  // after a test that failed it holds nothing up
  plain.unref()
  const o: Others = { args: s.args, env: { CROWLER_DUCKDUCKGO: `http://127.0.0.1:${(plain.address() as AddressInfo).port}/html/` }, asked: [], asks: false, cookies: false, said: [], end: () => { s.end(); plain.close(); plain.closeAllConnections() } }
  return o
}
