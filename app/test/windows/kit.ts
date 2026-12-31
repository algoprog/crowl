import { execFileSync } from 'node:child_process'
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import type { IncomingMessage } from 'node:http'
import { createServer } from 'node:https'
import type { AddressInfo } from 'node:net'
import { tmpdir } from 'node:os'
import { dirname, join } from 'node:path'
import { crc32, deflateSync } from 'node:zlib'
import type { Answer } from '../accounts/kit'
import { Driven, type Page } from '../drive'

export const wait = (ms: number) => new Promise(go => setTimeout(go, ms))
/** Tries again until it holds. */
export async function until<T>(what: string, f: () => Promise<T | false | 0 | null | undefined>, ms = 20_000): Promise<T> {
  for (const t = Date.now(); Date.now() - t < ms; await wait(150)) { const v = await f(); if (v) return v }
  throw new Error(`waited in vain for ${what}`)
}

export interface Hit { item: { id: number; title: string; kind: string; source: string; place: string; open: string }; score: number }

/** The real app on made-up files, in a folder of its own that is thrown away. It sees nothing else of this computer. */
export class Crowler {
  readonly at: string
  #driven: Driven
  search!: Page

  private constructor(at: string, driven: Driven) { this.at = at; this.#driven = driven }

  static async start(o: { files?: Record<string, string | Buffer>; settings?: object; args?: string[]; picks?: string; env?: Record<string, string> } = {}): Promise<Crowler> {
    const at = mkdtempSync(join(tmpdir(), 'crowler-test-'))
    for (const [name, text] of Object.entries(o.files ?? {})) { const p = join(at, 'files', name); mkdirSync(dirname(p), { recursive: true }); writeFileSync(p, text) }
    mkdirSync(join(at, 'files'), { recursive: true })
    mkdirSync(join(at, 'data'))
    writeFileSync(join(at, 'data/settings.json'), JSON.stringify({ files: { folders: [join(at, 'files')], apps: false }, meaning: { with: 'off' }, look: { close_on_blur: false, shortcut: '', wall_shortcut: '' }, ...o.settings }))
    const c = new Crowler(at, new Driven(join(at, 'data'), { ...o.env, ...(o.picks ? { CROWLER_PICKS: join(at, o.picks) } : {}) }, o.args))
    try { await c.#ready() } catch (e) { await c.end(); throw e }
    return c
  }
  async #ready(): Promise<void> {
    this.search = await this.page('index.html')
    await this.search.until('document.querySelector(".q input")')
  }
  /** Ends it, and starts it again on what it has kept, and on what `between` makes of that. */
  async again(o: { args?: string[]; env?: Record<string, string>; between?: () => void } = {}): Promise<void> {
    await this.#driven.end()
    o.between?.()
    this.#driven = new Driven(join(this.at, 'data'), o.env, o.args)
    await this.#ready()
  }

  page(name: string, ms?: number): Promise<Page> { return this.#driven.page(name, ms) }
  /** Asks the engine, as the windows do. */
  api<T>(path: string, method = 'GET', body?: unknown): Promise<T> {
    const o = { method, ...(body === undefined ? {} : { headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) }) }
    return this.search.run<T>(`fetch(${JSON.stringify(path)}, ${JSON.stringify(o)}).then(r => r.json())`)
  }
  async find(text: string, more: object = {}): Promise<Hit[]> { return (await this.api<{ results: Hit[] }>('/v1/search', 'POST', { text, ...more })).results }
  async settings(part: string): Promise<Page> {
    await this.search.run(`window.crowler.ask('settings', ${JSON.stringify(part)})`)
    const p = await this.page('settings.html')
    await p.until('document.querySelector(".in > *, .welcome .step")')
    return p
  }
  /** Types into the search field, in place of what is there, and waits until this holds for the window. */
  async type(text: string, until = 'true'): Promise<void> {
    await this.search.run('(() => { const i = document.querySelector(".q input"); i.focus(); i.select() })()')
    await this.search.key('Backspace')
    await this.search.type(text)
    await this.search.until(until)
  }
  /** The titles in the list. A row that is not drawn yet has no `innerText`. */
  rows(): Promise<string[]> { return this.search.run('[...document.querySelectorAll(".left .row b")].map(b => b.textContent)') }
  get noted(): string[][] { return this.#driven.noted }
  get pid(): number { return this.#driven.pid }
  gone(): Promise<boolean> { return this.#driven.gone() }
  /** What the app and the engine said. */
  get said(): string { return this.#driven.said }

  async end(): Promise<void> {
    try { await this.#driven.end() } finally { rmSync(this.at, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }) }
  }
}

/** As on a busy computer: a change is long on its way to the engine, and a question is not. */
export const slowly = (p: Page, on: boolean) => p.run(on ? 'void (window.quick ??= window.fetch, window.fetch = (at, o) => (o?.method === "PATCH" ? new Promise(go => setTimeout(go, 700)) : Promise.resolve()).then(() => window.quick(at, o)))' : 'void (window.fetch = window.quick)')

/** Presses the button with these words, in the row or part that has the others. */
export const press = (p: Page, words: string, among = 'body') => p.run(`(() => {
  const all = [...document.querySelectorAll('button')].filter(b => b.closest(${JSON.stringify(among)}) && (b.innerText.trim().startsWith(${JSON.stringify(words)}) || b.getAttribute('aria-label') === ${JSON.stringify(words)} || b.querySelector('b')?.innerText === ${JSON.stringify(words)}))
  if (!all[0]) throw new Error('no button ' + ${JSON.stringify(words)} + ' among ' + [...document.querySelectorAll('button')].map(b => b.innerText.trim() || b.getAttribute('aria-label')).join(' | '))
  all[0].click()
})()`)

/** Services that stand in for real ones: the app is led here for these hosts, over a secure line as always. */
export async function standIn(hosts: string[], answer: Answer): Promise<{ args: string[]; end(): void }> {
  const at = mkdtempSync(join(tmpdir(), 'crowler-line-'))
  execFileSync('openssl', ['req', '-x509', '-newkey', 'rsa:2048', '-nodes', '-keyout', join(at, 'key'), '-out', join(at, 'paper'), '-days', '2', '-subj', '/CN=made-up'], { stdio: 'ignore' })
  const s = createServer({ key: readFileSync(join(at, 'key')), cert: readFileSync(join(at, 'paper')) }, (q, r) => void (async () => {
    const body = await whole(q), url = new URL(q.url ?? '/', `https://${q.headers.host}`)
    const v = await answer({ url, method: q.method ?? 'GET', headers: q.headers as Record<string, string>, body, json: body.startsWith('{') ? JSON.parse(body) : Object.fromEntries(new URLSearchParams(body)) })
    const a = v instanceof Response ? v : v === undefined ? new Response('', { status: 404 }) : Response.json(v)
    r.writeHead(a.status, [...a.headers].flat())
    r.end(Buffer.from(await a.arrayBuffer()))
  })().catch(e => { r.writeHead(500); r.end(String(e)) }))
  rmSync(at, { recursive: true })
  await new Promise<void>(go => s.listen(0, '127.0.0.1', go))
  // after a test that failed it holds nothing up
  s.unref()
  const to = `127.0.0.1:${(s.address() as AddressInfo).port}`
  return { args: [`--host-resolver-rules=${hosts.map(h => `MAP ${h} ${to}`).join(', ')}`, '--ignore-certificate-errors'], end: () => { s.close(); s.closeAllConnections() } }
}
async function whole(q: IncomingMessage): Promise<string> { const all: Buffer[] = []; for await (const c of q) all.push(c as Buffer); return Buffer.concat(all).toString() }
/** A picture of one colour. */
export function picture(width: number, height: number, [r, g, b]: [number, number, number]): Buffer {
  const chunk = (name: string, data: Buffer) => { const d = Buffer.concat([Buffer.from(name), data]), n = Buffer.alloc(4), c = Buffer.alloc(4); n.writeUInt32BE(data.length); c.writeUInt32BE(crc32(d)); return Buffer.concat([n, d, c]) }
  const head = Buffer.alloc(13)
  head.writeUInt32BE(width)
  head.writeUInt32BE(height, 4)
  head.set([8, 2], 8)
  const row = Buffer.concat([Buffer.from([0]), Buffer.concat(Array.from({ length: width }, () => Buffer.from([r, g, b])))])
  return Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk('IHDR', head), chunk('IDAT', deflateSync(Buffer.concat(Array.from({ length: height }, () => row)))), chunk('IEND', Buffer.alloc(0))])
}
export const html = (body: string, headers: Record<string, string> = {}) => new Response(`<!doctype html><html><head><meta charset="utf-8"><title>Made up</title></head><body>${body}</body></html>`, { headers: { 'content-type': 'text/html; charset=utf-8', ...headers } })

const field = (label: string) => `[...document.querySelectorAll('input, textarea, select')].filter(x => x.getAttribute('aria-label') === ${JSON.stringify(label)}).at(-1)`
const ready = (p: Page, label: string) => p.until(`(f => f && !f.disabled)(${field(label)})`)
/** Writes into the last field with this name, in place of what is there, and leaves it. */
export async function fill(p: Page, label: string, text: string): Promise<void> {
  await ready(p, label)
  await p.run(`(() => { const i = ${field(label)}; i.focus(); i.select() })()`)
  await p.key('Backspace')
  await p.send('Input.insertText', { text })
  await p.run('document.activeElement.blur()')
}
/** Sets what is not typed: a slider, or one of a list. */
export async function put(p: Page, label: string, value: string | number): Promise<void> {
  await ready(p, label)
  await p.run(`(() => { const i = ${field(label)}; Object.getOwnPropertyDescriptor(Object.getPrototypeOf(i), 'value').set.call(i, ${JSON.stringify(String(value))}); i.dispatchEvent(new Event(i.tagName === 'SELECT' ? 'change' : 'input', { bubbles: true })) })()`)
}
