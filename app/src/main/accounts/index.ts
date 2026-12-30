import { randomBytes } from 'node:crypto'
import { readdir, rm } from 'node:fs/promises'
import { join } from 'node:path'
import { app } from 'electron'
import type { Account, Config, Service, Typed } from '@shared/types'
import type { Engine } from '../engine'
import { bare, profile } from '../host'
import { inside } from '../inside'
import { keys } from './readers/keys'
import { type Picture, iconOf, kept } from './icon'
import { calendar, mail } from './mail'
import { AT_NAGET, atNaget } from './naget'
import type { Reader, Who } from './service'
import { windows } from './readers/windows'
import { type Fetch, SignedOut, Web, serversOf } from './web'
import { Hidden, settle, signIn, through } from './window'
import { work } from './work'

/** The services the app reads itself, in the order they are shown. */
const readers: Reader[] = [...windows, ...keys]
const reader = (service: string) => readers.find(r => r.id === service)
const presets = [...mail, calendar]

/** The user's online accounts: signing in and out, and reading them for the engine. */
export class Accounts {
  readonly #engine: Engine
  readonly #config: () => Config

  constructor(engine: Engine, config: () => Config) {
    this.#engine = engine
    this.#config = config
  }

  services(): Service[] {
    const own = readers.map(({ id, name, about, colour, key, window }): Service => ({
      id, name, about, colour, ...(window?.forbids ? { forbids: true } : {}),
      fields: key ? [
        ...(key.server === undefined ? [] : [{ id: 'server' as const, label: 'Server', hint: key.server, optional: key.usual !== undefined }]),
        ...(key.address === undefined ? [] : [{ id: 'address' as const, label: key.called ?? 'Mail address', hint: key.address }]),
        { id: 'secret' as const, label: key.label ?? 'Key', hidden: true },
      ] : [],
      ...(key ? { steps: key.steps, ...(key.link ? { link: key.link } : {}) } : {}),
    }))
    return [...own, ...presets.map(({ id, name, about, colour, fields, steps, link }) => ({ id, name, about, colour, fields, ...(steps ? { steps } : {}), ...(link ? { link } : {}) }))]
  }

  /** Opens the service's own page. The account is kept once somebody is signed in there. */
  async signIn(service: string, id?: string): Promise<{ id: string; name: string } | null> {
    const r = reader(service)
    if (!r?.window) throw new Error('This service is not signed in to in a window.')
    const own = id ?? fresh()
    const who = await signIn({ name: r.name, start: r.window.start, hosts: r.window.hosts, profile: own, who: web => r.who(web, '', { server: '', address: '' }) })
    if (who && this.#other(id, who)) throw new Error(`You signed in as ${who.name}, which is another account. Add it as one of its own.`)
    if (!who) { if (!id) await empty(own); return null }
    void iconOf(r.id, r.home, through(profile(own))).catch(() => {})
    return this.#keep(service, own, who, id !== undefined)
  }

  /** Connects with what was typed, after trying it. The secret goes to the system's keychain. */
  async connect(service: string, typed: Typed, id?: string): Promise<{ id: string; name: string }> {
    const own = id ?? fresh(), secret = typed.secret?.trim() ?? '', p = presets.find(x => x.id === service), r = reader(service)
    let who: Who | null
    if (p) {
      const w = p === calendar ? { calendar: true } : { mail: { address: typed.address?.trim() ?? '', server: p.server ?? typed.server?.trim() ?? '' } }
      const { name } = await this.#engine.ask<{ name: string }>('POST', '/v1/connect', { with: w, secret })
      who = { name, me: typed.address?.trim() || name, with: w }
    } else if (r?.key) {
      const address = typed.address?.trim() ?? '', wrong = new Error(`${r.name} does not know this key.`)
      let why: unknown
      who = null
      for (const server of r.key.server === undefined ? [''] : serversOf(typed.server?.trim() || r.key.usual || '')) {
        try {
          const is = await r.who(new Web(unknown, r.pause), secret, { server, address })
          if (is) { who = { ...is, with: { ...(server ? { server } : {}), ...(address ? { address } : {}), ...is.with } }; break }
          why = wrong
        } catch (e) { if (e instanceof SignedOut) why = wrong; else why ??= e }
      }
      if (!who) throw why
    } else throw new Error('There is no such service.')
    if (this.#other(id, who)) throw new Error(`This belongs to ${who.name}, which is another account. Add it as one of its own.`)
    await this.#engine.ask('PUT', `/v1/key/${encodeURIComponent(`account:${own}`)}`, { key: secret })
    const home = p ? p.home : r!.home
    if (home) void iconOf(service, home, unknown).catch(() => {})
    return this.#keep(service, own, who, id !== undefined)
  }

  /** Whether an account is signed in to again as somebody else. */
  #other(id: string | undefined, who: Who): boolean {
    const had = id && this.#config().accounts.find(a => a.id === id)?.with.me
    return Boolean(had && who.me && had !== who.me)
  }

  async #keep(service: string, id: string, who: Who, again: boolean): Promise<{ id: string; name: string }> {
    const all = this.#config().accounts, made = { me: who.me, ...who.with }
    if (!again) await this.#engine.ask('PATCH', '/v1/settings', { accounts: [...all, { id, service, name: who.name, with: made }] })
    else {
      await this.#engine.ask('PATCH', '/v1/settings', { accounts: all.map(a => (a.id === id ? { ...a, with: { ...a.with, ...made } } : a)) })
      await this.#engine.ask('PATCH', `/v1/source/${encodeURIComponent(`${service}:${id}`)}`, { do: 'read' })
    }
    return { id, name: who.name }
  }

  /** Forgets the sign-ins the settings no longer name: of accounts and websites that were taken out. */
  async signOut(old: Config, now: Config): Promise<void> {
    const kept = new Set(signIns(now))
    for (const id of new Set(signIns(old))) if (!kept.has(id)) await empty(id)
    for (const { id } of old.accounts) if (!kept.has(id)) await this.#engine.ask('PUT', `/v1/key/${encodeURIComponent(`account:${id}`)}`, { key: '' })
  }

  /** Clears away what was left of sign-ins while the app was closed. Before any of them is used. */
  async tidy(): Promise<void> {
    const at = join(app.getPath('userData'), 'Partitions'), kept = new Set(signIns(this.#config()))
    for (const name of await readdir(at).catch(() => [])) if (!kept.has(decodeURIComponent(name))) await rm(join(at, name), { recursive: true, force: true }).catch(() => {})
  }

  /** Signs in to any website, for reading it as the user sees it. Gives the name the sign-in is kept under. */
  async signSite(url: string): Promise<string | null> {
    const host = new URL(url).host, own = `site-${host.replace(/[^a-z0-9.-]/gi, '-')}`
    return await signIn({ name: host, start: url, profile: own }) ? own : null
  }

  /** Signs in to Naget, whose key the engine then has. False: the window was closed before that. */
  async signInNaget(): Promise<boolean> {
    const own = await atNaget().finally(() => empty(AT_NAGET))
    if (!own) return false
    await this.#engine.ask('PUT', '/v1/key/naget', { key: own.key })
    await this.#engine.ask('PATCH', '/v1/settings', { web: { key: 'naget' }, naget: { account: own.name } })
    return true
  }

  /** Reads one account for the engine, which asked for it. */
  async read(a: Account, key: string, cursor: string, hand: (batch: object) => Promise<void>, stop: AbortSignal): Promise<void> {
    const r = reader(a.service)
    if (!r) throw new Error(`This version of Crowler does not read “${a.service}”.`)
    const s = profile(a.id), hidden = r.window && new Hidden(s)
    try {
      await work(r, a, key, cursor, new Web(r.window ? through(s) : unknown, r.pause, stop, hidden), {
        hand,
        known: ids => this.#engine.ask('POST', '/v1/known', { source: `${a.service}:${a.id}`, ids }),
      }, stop)
    } finally {
      hidden?.close()
      if (r.window) await settle(s).catch(() => {})
    }
  }

  /** The icon of a service, an account or a website. */
  async icon(source: string): Promise<Picture | null> {
    const [of = '', id = ''] = source.split(':')
    if (of === 'service') return kept(id)
    if (of === 'web') {
      const start = this.#config().sites.find(s => s.id === id)?.start[0]
      return start && URL.canParse(start) ? iconOf(`site-${new URL(start).host.replace(/[^a-z0-9.-]/gi, '-')}`, start, from(start)) : null
    }
    const home = reader(of)?.home ?? presets.find(p => p.id === of)?.home
    return home ? iconOf(of, home, from(home)) : kept(of)
  }
}

const signIns = (c: Config) => [...c.accounts.map(a => a.id), ...c.sites.map(s => s.signed_in).filter(Boolean)]
const fresh = () => randomBytes(5).toString('hex')
/** Asks as a visitor nobody knows: nothing of any sign-in goes along. */
const unknown: Fetch = (url, init) => through(bare(), false)(url, init)
/** The same for what a page names, such as its icon: a public one leads nowhere inside this computer or its network. */
const from = (page: string): Fetch => async (url, init) => {
  if (await inside(url, bare()) && !await inside(page, bare())) throw new Error('This page leads to an address inside your network.')
  return unknown(url, init)
}
async function empty(id: string): Promise<void> {
  const s = profile(id)
  await s.clearStorageData()
  await s.clearCache()
}
