import { type ChildProcess, spawn } from 'node:child_process'
import { existsSync, readFileSync, statSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { createInterface } from 'node:readline'
import { app } from 'electron'
import { patience } from './again'

const NAME = process.platform === 'win32' ? 'crowler-engine.exe' : 'crowler-engine'

/** The engine: a program of its own that keeps the index and answers. It starts with the app and ends with it. */
export class Engine {
  #at: { port: number; token: string } | null = null
  #child: ChildProcess | null = null
  #ending = false
  #rest = patience()
  #next: NodeJS.Timeout | undefined
  #waiting: (() => void)[] = []

  readonly data: string
  readonly on: (ready: boolean, error: string) => void

  readonly waiting: () => boolean

  /** `on` is told when it is ready, and when it is not, with the reason. `waiting`: the user has not said yet what may be read. */
  constructor(data: string, on: (ready: boolean, error: string) => void, waiting: () => boolean) {
    this.data = data
    this.on = on
    this.waiting = waiting
  }

  static path(): string {
    // an installed Crowler runs the engine it came with and no other: it may read what the system lets only Crowler read
    if (app.isPackaged) return join(process.resourcesPath, 'engine', NAME)
    if (process.env.CROWLER_ENGINE) return process.env.CROWLER_ENGINE
    // the one built last: packing leaves another beside the one being worked on
    const built = ['debug', 'release'].map(k => resolve(app.getAppPath(), '../target', k, NAME)).filter(p => existsSync(p))
    return built.sort((a, b) => statSync(b).mtimeMs - statSync(a).mtimeMs)[0] ?? NAME
  }

  start(): void {
    let said = ''
    // it looks for new versions of the app it belongs to, but not for one that is being written or tested
    const looks = process.env.CROWLER_UPDATES || app.isPackaged && !process.env.CROWLER_QUIET
    const c = spawn(Engine.path(), ['--data', this.data, 'serve', '--with-parent', '--with-windows', ...(looks ? ['--app', app.getVersion()] : []), ...(this.waiting() ? ['--waiting'] : [])], { stdio: ['pipe', 'pipe', 'pipe'], windowsHide: true })
    this.#child = c
    c.stderr.on('data', d => { said = (said + d).slice(-2000); if (!app.isPackaged) process.stderr.write(d) })
    // its first line says where to ask
    createInterface(c.stdout).on('line', line => {
      if (this.#at || !line.startsWith('{')) return
      this.#ready(JSON.parse(line))
    })
    c.on('error', e => { said = e.message })
    c.on('close', (code, signal) => {
      this.#child = null
      if (this.#ending) return
      this.#at = null
      if (said.includes('already running') && this.#join()) return
      this.on(false, said.trim().split('\n').pop() || `The engine ended by itself (${signal ?? code}).`)
      this.#next = setTimeout(() => this.now(), this.#rest())
    })
  }

  /** Starts it at once when it is only waiting for its next try. */
  now(): void {
    clearTimeout(this.#next)
    if (!this.#child && !this.#ending) this.start()
  }

  #ready(at: { port: number; token: string }): void {
    this.#at = at
    this.on(true, '')
    for (const go of this.#waiting.splice(0)) go()
  }

  /** One started from the command line is used as it is. */
  #join(): boolean {
    try {
      this.#ready(JSON.parse(readFileSync(join(this.data, 'engine.json'), 'utf8')))
      return true
    } catch {
      return false
    }
  }

  async stop(): Promise<void> {
    this.#ending = true
    const c = this.#child
    if (!c) return
    const gone = new Promise(done => c.once('close', done))
    c.stdin?.end()
    await Promise.race([gone, new Promise(done => setTimeout(done, 6000))])
    c.kill('SIGKILL')
  }

  get ready(): boolean { return this.#at !== null }

  /** Until it can be asked. */
  async #here(): Promise<{ port: number; token: string }> {
    while (!this.#at) await new Promise<void>(go => { this.#waiting.push(go); setTimeout(go, 15_000) })
    return this.#at
  }

  /** Hands a request on, with the key only the app knows. */
  async fetch(path: string, init: RequestInit & { duplex?: 'half' } = {}): Promise<Response> {
    const at = await this.#here()
    return fetch(`http://127.0.0.1:${at.port}${path}`, { ...init, headers: { ...(init.headers as Record<string, string>), authorization: `Bearer ${at.token}` } })
  }

  async ask<T>(method: string, path: string, body?: unknown): Promise<T> {
    const r = await this.fetch(path, { method, ...(body === undefined ? {} : { body: JSON.stringify(body), headers: { 'content-type': 'application/json' } }) })
    const v = await r.json() as T & { error?: string }
    if (!r.ok) throw new Error(v.error ?? `The engine answered ${r.status}.`)
    return v
  }

  /** Hears what the engine tells, for as long as the app runs. */
  async listen(path: string, on: (v: never) => void): Promise<void> {
    while (!this.#ending) {
      try {
        const r = await this.fetch(path)
        let rest = ''
        for await (const piece of r.body!.pipeThrough(new TextDecoderStream() as never) as unknown as AsyncIterable<string>) {
          const lines = (rest + piece).split('\n')
          rest = lines.pop()!
          for (const l of lines) if (l.startsWith('data:')) on(JSON.parse(l.slice(5)) as never)
        }
      } catch { /* it fell or is not up yet: ask again */ }
      await new Promise(go => setTimeout(go, 400))
    }
  }
}
