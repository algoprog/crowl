import { readFile } from 'node:fs/promises'
import { extname, join, normalize, sep } from 'node:path'
import { app, net, protocol } from 'electron'
import type { Accounts } from './accounts'
import type { Engine } from './engine'
import { icon } from './icons'

const TYPES: Record<string, string> = { '.html': 'text/html', '.js': 'text/javascript', '.css': 'text/css', '.svg': 'image/svg+xml', '.png': 'image/png', '.woff2': 'font/woff2', '.json': 'application/json' }
const RULES = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self'; font-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'"

/** What came from elsewhere may only be looked at: it runs nothing and brings in nothing. */
const LOOK = { 'content-security-policy': "default-src 'none'; style-src 'unsafe-inline'; sandbox", 'x-content-type-options': 'nosniff' }

protocol.registerSchemesAsPrivileged([{ scheme: 'crowler', privileges: { standard: true, secure: true, supportFetchAPI: true, stream: true, codeCache: true } }])

/** `crowler://app/…` is all the app's windows can reach: their own files, the engine, and icons of this computer. */
export function serve(engine: Engine, accounts: Accounts): void {
  const root = join(import.meta.dirname, '../renderer')
  const dev = !app.isPackaged && process.env.ELECTRON_RENDERER_URL
  protocol.handle('crowler', async r => {
    const u = new URL(r.url)
    if (u.host !== 'app') return new Response(null, { status: 404 })
    try {
      if (u.pathname.startsWith('/v1/')) {
        const body = r.method === 'GET' || r.method === 'HEAD' ? {} : { body: Buffer.from(await r.arrayBuffer()) }
        const type = r.headers.get('content-type')
        const a = await engine.fetch(u.pathname + u.search, { method: r.method, signal: r.signal, headers: type ? { 'content-type': type } : {}, ...body })
        return new Response(a.body, { status: a.status, headers: { 'content-type': a.headers.get('content-type') ?? '', 'cache-control': a.headers.get('cache-control') ?? 'no-store', ...LOOK } })
      }
      if (u.pathname.startsWith('/icon/')) {
        const p = await icon(engine, accounts, u.pathname.slice(6))
        return p ? new Response(new Uint8Array(p.bytes), { headers: { 'content-type': p.mime, 'cache-control': 'private, max-age=86400', ...LOOK } }) : new Response(null, { status: 404 })
      }
      // while it is written, the pages come from the workshop
      if (dev) return await net.fetch(dev + u.pathname + u.search, { bypassCustomProtocolHandlers: true })
      const file = normalize(join(root, decodeURIComponent(u.pathname)))
      if (!file.startsWith(root + sep)) return new Response(null, { status: 404 })
      return new Response(new Uint8Array(await readFile(file)), { headers: { 'content-type': TYPES[extname(file)] ?? 'application/octet-stream', 'content-security-policy': RULES, 'x-content-type-options': 'nosniff' } })
    } catch (e) {
      if (r.signal.aborted) return new Response(null, { status: 499 })
      return Response.json({ error: e instanceof Error ? e.message : String(e) }, { status: 502 })
    }
  })
}
