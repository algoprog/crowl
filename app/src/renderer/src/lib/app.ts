import { useEffect, useSyncExternalStore } from 'react'
import type { Asked, Config, Patch, Status, Told, Update } from '@shared/types'
import { searcher } from './searchers'

declare global {
  interface Window {
    crowler: { ask(name: string, ...a: unknown[]): Promise<unknown>; told(on: (t: Told) => void): () => void; platform: NodeJS.Platform; glass: boolean; pathOf(f: File): string }
  }
}

/** What the app itself does for a window: open, copy, sign in. */
export const app = new Proxy({} as Asked, {
  // what goes wrong comes in the app's own words, without what Electron puts before them
  get: (_t, name: string) => (...a: unknown[]) => window.crowler.ask(name, ...a).catch(e => { throw new Error(wrong(e).replace(/^Error invoking remote method '\w+': (\w*Error: )?/, '')) }),
})
export const mac = window.crowler.platform === 'darwin'
/** Some Linux desktops give no app a key of its own, and say nothing about it. */
export const KEYS_HINT = window.crowler.platform === 'linux' ? 'If nothing happens, choose keys for the command “crowler” in the settings of your desktop' : undefined

/** Asks the engine. What goes wrong is thrown in its words. */
export async function api<T>(method: string, path: string, body?: unknown, signal?: AbortSignal): Promise<T> {
  const raw = body instanceof Blob
  const r = await fetch(path, { method, signal: signal ?? null, ...(body === undefined ? {} : { body: raw ? body : JSON.stringify(body), headers: { 'content-type': raw ? body.type : 'application/json' } }) })
  const v = await r.json() as T & { error?: string }
  if (!r.ok) throw new Error(v.error ?? 'The engine did not answer.')
  return v
}
export const get = <T>(path: string, signal?: AbortSignal) => api<T>('GET', path, undefined, signal)
export const post = <T>(path: string, body: unknown = {}, signal?: AbortSignal) => api<T>('POST', path, body, signal)
export const wrong = (e: unknown) => (e instanceof Error ? e.message : String(e))

/** Something many parts of a window look at. */
export class Kept<T> {
  #on = new Set<() => void>()
  now: T
  constructor(now: T) { this.now = now }
  set(v: T): void { this.now = v; for (const f of this.#on) f() }
  #sub = (f: () => void) => { this.#on.add(f); return () => { this.#on.delete(f) } }
  use = (): T => useSyncExternalStore(this.#sub, () => this.now)
}

export const config = new Kept<Config | null>(null)
/** Where pages of the web are looked for: out there, by the one the user chose, and among those that are kept here. */
export const webOf = (c: Config | null) => { const out = c?.web.on === true, here = c?.naget.topics.some(t => t.on) === true; return { who: searcher(c), out, here, any: out || here } }
export type WebOf = ReturnType<typeof webOf>
export const status = new Kept<Status | null>(null)
export const update = new Kept<Update | null>(null)
export const engine = new Kept<{ ready: boolean; error: string }>({ ready: false, error: '' })
/** What went wrong and should be seen, the newest last. */
export const troubles = new Kept<string[]>([])
export const trouble = (e: unknown) => {
  const t = wrong(e)
  if (t && !troubles.now.includes(t)) troubles.set([...troubles.now.slice(-2), t])
}
export const settled = (t: string) => troubles.set(troubles.now.filter(x => x !== t))

/** What a change makes of the settings. The usual value, which `null` puts back, is the engine's to say. */
function changed<T>(now: T, p: unknown): T {
  if (p === null) return now
  if (typeof p !== 'object' || Array.isArray(p) || !now || typeof now !== 'object') return p as T
  return { ...now, ...Object.fromEntries(Object.entries(p).map(([k, v]) => [k, changed((now as Record<string, unknown>)[k], v)])) }
}
let line = Promise.resolve(), under = 0
/** Changes settings. The window follows at once; the changes reach the engine one after another, and its word is the last. */
export function set(p: Patch<Config>): Promise<void> {
  if (config.now) config.set(changed(config.now, p))
  under++
  return line = line.then(() => api<Config>('PATCH', '/v1/settings', p)).then(c => { if (!--under) config.set(c) }, async e => { under--; trouble(e); await load() })
}
/** Until the engine has every change made so far. A question whose answer hangs on the settings waits for this. */
export const arrived = (): Promise<void> => line

const search = location.pathname.endsWith('/index.html')
/** Whether this is the search window, put away. It stays drawn, to be there at once, but it rests: until it is shown
 * nothing on it moves, asks or changes. */
export const away = new Kept(search)
const late = new Map<Kept<never>, never>()
function take<T>(of: Kept<T>, v: T): void { if (away.now) late.set(of as Kept<never>, v as never); else of.set(v) }
function rest(on: boolean): void {
  away.set(on)
  document.documentElement.classList.toggle('resting', on)
  if (on) return
  for (const [of, v] of late) of.set(v)
  late.clear()
}
rest(search)

const hears = new Set<(t: Told) => void>()
export function useTold(on: (t: Told) => void): void {
  useEffect(() => { hears.add(on); return () => { hears.delete(on) } }, [on])
}
window.crowler.told(t => {
  if (search && (t.what === 'shown' || t.what === 'hidden')) rest(t.what === 'hidden')
  if (t.what === 'settings' && !under) config.set(t.value)
  if (t.what === 'status') take(status, t.value)
  if (t.what === 'update') take(update, t.value)
  if (t.what === 'engine') { engine.set(t.value); if (t.value.ready) void load() }
  if ((t.what === 'trouble' || t.what === 'settings-error') && t.value) trouble(t.value)
  for (const f of hears) f(t)
})

let again: ReturnType<typeof setTimeout> | undefined, tries = 0
/** Gets the settings, and how things stand. Each counts as soon as it comes; when one does not, all are asked for again. */
export async function load(): Promise<void> {
  clearTimeout(again)
  const got = await Promise.allSettled([
    get<Config>('/v1/settings').then(c => { if (!under) config.set(c); engine.set({ ready: true, error: '' }) }),
    get<Status>('/v1/status').then(s => status.set(s)),
    get<Update>('/v1/update').then(u => update.set(u)),
  ])
  if (got.every(g => g.status === 'fulfilled')) { tries = 0; return }
  clearTimeout(again)
  again = setTimeout(() => void load(), Math.min(30_000, 500 * 2 ** tries++))
}

/** Light enough that dark words stand on it. */
const light = (hex: string) => {
  const n = parseInt(hex.slice(1), 16)
  return (0.299 * (n >> 16 & 255) + 0.587 * (n >> 8 & 255) + 0.114 * (n & 255)) > 140
}
/** Puts the look the user chose on the window. */
export function useLook(): void {
  const c = config.use()
  useEffect(() => {
    if (!c) return
    const r = document.documentElement, l = c.look
    const accent = /^#[0-9a-f]{6}$/i.test(l.accent) ? l.accent : '#d4b158'
    r.dataset.rows = l.rows
    r.dataset.os = window.crowler.platform
    r.dataset.glass = window.crowler.glass ? 'yes' : 'no'
    r.style.setProperty('--amber', accent)
    r.style.setProperty('--accfg', light(accent) ? '#1a1306' : '#ffffff')
    r.style.setProperty('--scale', String(Math.min(2, Math.max(0.7, l.scale))))
    let own = document.getElementById('own')
    if (!own) { own = document.createElement('style'); own.id = 'own'; document.head.append(own) }
    own.textContent = l.css
  }, [c])
}
