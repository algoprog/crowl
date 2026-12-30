import { type ChildProcess, spawn } from 'node:child_process'
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'

/** Runs the app and works its windows as a person does: types, presses keys, looks. For tests and pictures. */
export interface Page { run<T>(code: string): Promise<T>; key(k: string, mod?: ('Meta' | 'Control' | 'Shift' | 'Alt')[]): Promise<void>; type(t: string): Promise<void>; shot(file: string, size?: [number, number]): Promise<void>; until(code: string, ms?: number): Promise<void>; send(method: string, params?: object): Promise<Record<string, unknown>>; close(): void }
const wait = (ms: number) => new Promise(go => setTimeout(go, ms))
const root = join(import.meta.dirname, '..')

export class Driven {
  #p: ChildProcess
  said = ''
  readonly data: string
  constructor(data: string, more: Record<string, string> = {}, args: string[] = []) {
    this.data = data
    // a home of its own beside its data: what the user has on this computer is neither read nor changed
    const home = join(data, '../home'), env: NodeJS.ProcessEnv = { ...process.env, HOME: home, USERPROFILE: home, APPDATA: join(home, 'AppData/Roaming'), LOCALAPPDATA: join(home, 'AppData/Local'), XDG_CONFIG_HOME: join(home, '.config'), XDG_DATA_HOME: join(home, '.local/share') }
    for (const k of ['CLAUDE_CONFIG_DIR', 'CODEX_HOME', 'COPILOT_HOME']) delete env[k]
    for (const k of ['APPDATA', 'LOCALAPPDATA', 'XDG_CONFIG_HOME', 'XDG_DATA_HOME']) mkdirSync(env[k]!, { recursive: true })
    // the packed app, when one is named, or the one being written
    const packed = process.env.CROWLER_APP, bin = packed ?? (process.platform === 'darwin' ? join(root, 'node_modules/electron/dist/Electron.app/Contents/MacOS/Electron') : join(root, 'node_modules/electron/dist/electron'))
    this.#p = spawn(bin, [...(packed ? [] : ['-r', join(import.meta.dirname, 'still.cjs'), root]), '--remote-debugging-port=0', '--remote-allow-origins=*', ...args], { env: { ...env, CROWLER_DATA: data, CROWLER_QUIET: '1', CROWLER_KEYS: 'here', ...more }, stdio: ['ignore', 'pipe', 'pipe'] })
    for (const o of [this.#p.stdout, this.#p.stderr]) o?.on('data', d => { this.said += d })
  }

  get pid(): number { return this.#p.pid! }

  /** Where it can be asked. It picks a port each time it starts, and writes it down. */
  get port(): number { return Number(readFileSync(join(this.data, 'DevToolsActivePort'), 'utf8').split('\n')[0]) }

  /** What the app would have done to the computer: ["open", "/…/plan.txt"]. */
  get noted(): string[][] { return [...this.said.matchAll(/^noted (\[.*\])$/gm)].map(m => JSON.parse(m[1]!) as string[]) }

  /** The window that shows this page. */
  async page(name: string, ms = 30_000): Promise<Page> {
    for (const t = Date.now(); Date.now() - t < ms; await wait(150)) {
      try {
        const all = await (await fetch(`http://127.0.0.1:${this.port}/json`, { signal: AbortSignal.timeout(2000) })).json() as { url: string; type: string; webSocketDebuggerUrl: string }[]
        const at = all.find(p => p.type === 'page' && p.url.includes(name))
        if (at) return await open(at.webSocketDebuggerUrl)
      } catch { /* not yet */ }
    }
    throw new Error(`no window with ${name}\n${this.said}`)
  }

  /** Until it has ended by itself. Its engine is gone in a moment, but on a busy computer Electron waits long for its own helpers. */
  async gone(ms = 25_000): Promise<boolean> {
    for (const t = Date.now(); Date.now() - t < ms; await wait(50)) if (this.#p.exitCode !== null || this.#p.signalCode) return true
    return false
  }

  /** Tells it to end, and holds it to that: it must do so by itself, and nothing unexpected may have happened in it. */
  async end(): Promise<void> {
    this.#p.kill('SIGTERM')
    if (!await this.gone()) { this.#p.kill('SIGKILL'); throw new Error('Crowler did not end when it was told to.') }
    const bad = /^unexpected: .*$/m.exec(this.said)
    if (bad) throw new Error(this.said.slice(bad.index, bad.index + 1500))
  }
}

const CODES: Record<string, [string, number]> = { Enter: ['Enter', 13], Tab: ['Tab', 9], Escape: ['Escape', 27], ArrowDown: ['ArrowDown', 40], ArrowUp: ['ArrowUp', 38], ArrowLeft: ['ArrowLeft', 37], ArrowRight: ['ArrowRight', 39], Backspace: ['Backspace', 8] }
async function open(url: string): Promise<Page> {
  const s = new WebSocket(url)
  await new Promise((go, no) => { s.onopen = go; s.onerror = no })
  let n = 0
  const waits = new Map<number, [(v: Record<string, unknown>) => void, (e: Error) => void]>()
  s.onmessage = m => {
    const v = JSON.parse(String(m.data)) as { id?: number; result?: Record<string, unknown>; error?: { message: string } }
    const w = v.id === undefined ? undefined : waits.get(v.id)
    if (!w) return
    waits.delete(v.id!)
    if (v.error) w[1](new Error(v.error.message)); else w[0](v.result ?? {})
  }
  // a window may close at the very press of its button: nobody waits for its answer for ever
  const gone = () => new Error('the window is gone')
  s.onclose = () => { for (const w of waits.values()) w[1](gone()); waits.clear() }
  const send = (method: string, params: object = {}) => new Promise<Record<string, unknown>>((go, no) => { if (s.readyState !== WebSocket.OPEN) { no(gone()); return } waits.set(++n, [go, no]); s.send(JSON.stringify({ id: n, method, params })) })
  const run = async <T,>(code: string): Promise<T> => {
    const r = await send('Runtime.evaluate', { expression: code, awaitPromise: true, returnByValue: true }) as { result: { value: T }; exceptionDetails?: { text: string; exception?: { description?: string } } }
    if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description ?? r.exceptionDetails.text)
    return r.result.value
  }
  return {
    send, run,
    close: () => s.close(),
    async key(k, mod = []) {
      const bits = { Alt: 1, Control: 2, Meta: 4, Shift: 8 }
      const [code, vk] = CODES[k] ?? [/^\d$/.test(k) ? `Digit${k}` : /^[a-z]$/i.test(k) ? `Key${k.toUpperCase()}` : k, k.toUpperCase().charCodeAt(0)]
      const e = { key: k, code, windowsVirtualKeyCode: vk, modifiers: mod.reduce((a, m) => a | bits[m], 0) }
      await send('Input.dispatchKeyEvent', { type: k === 'Enter' ? 'keyDown' : 'rawKeyDown', ...e, ...(k === 'Enter' ? { text: '\r' } : {}) })
      await send('Input.dispatchKeyEvent', { type: 'keyUp', ...e })
    },
    async type(t) { for (const c of t) { await send('Input.insertText', { text: c }); await wait(12) } },
    async until(code, ms = 15_000) {
      for (const t = Date.now(); Date.now() - t < ms; await wait(80)) if (await run<unknown>(`!!(${code})`).catch(() => false)) return
      const shows = await run<string>('(document.querySelector(".in") ?? document.body).innerText.replace(/\\s+/g, " ").slice(0, 3000)').catch(String)
      throw new Error(`waited in vain for ${code}\nThe window shows: ${shows}`)
    },
    async shot(file, size) {
      if (size) await send('Emulation.setDeviceMetricsOverride', { width: size[0], height: size[1], deviceScaleFactor: 2, mobile: false })
      const r = await send('Page.captureScreenshot', { format: 'png' }) as { data: string }
      writeFileSync(file, Buffer.from(r.data, 'base64'))
    },
  }
}
