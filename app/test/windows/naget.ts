import { createHash } from 'node:crypto'
import { createServer } from 'node:http'
import type { AddressInfo } from 'node:net'

export interface Looked { query: string; depth: string; target_results: number; freshness?: { after?: string; before?: string }; /** The key that came along. */ key: string }
/** What else it was asked: "POST /read", with which key, and what came along. `file`: when that was no JSON. */
export interface Asked { what: string; key: string; body: Record<string, unknown>; file?: Buffer }
/** What it says: JSON, a file, or with which number it refuses. */
type Says = object | Buffer | number
/** Why it refuses, in its own words. */
class No {
  readonly status: number; readonly code: string; readonly details: object | undefined
  readonly type = 'made_up'; readonly message = 'made up'
  constructor(status: number, code: string, details?: object) { this.status = status; this.code = code; this.details = details }
}
export interface MadeUp { settings: { base_url: string }; /** What the web was searched for. */ asked: Looked[]; all: Asked[]; end(): void }

/** Of a text the sentences that have one of the longer words of a question, as the context filter gives them. */
function sentences(text: string, question: string): { text: string }[] {
  const words = question.toLowerCase().split(/[^\p{L}\p{N}]+/u).filter(w => w.length > 3)
  return text.split('\n\n').map(p => (p.match(/[^.!?]+[.!?]*\s*/g) ?? []).map(s => s.trim()).filter(s => words.some(w => s.toLowerCase().includes(w))).join('\n')).filter(Boolean).map(text => ({ text }))
}
/**
 * Stands in for Naget: `find` says which pages there are for some words, or with which number it refuses. It has one
 * account, Ada's, for every key but "wrong". `more` answers what it does not know itself.
 */
export async function naget(find: (query: string) => object[] | number, more: (a: Asked) => Says | undefined = () => undefined): Promise<MadeUp> {
  const asked: Looked[] = [], all: Asked[] = []
  const answer = (a: Asked): Says => {
    if (a.what === 'POST /context') {
      const v = a.body as unknown as Looked, found = find(v.query)
      asked.push({ ...v, key: a.key })
      return typeof found === 'number' ? found : { id: 'a', status: 'succeeded', data: found, usage: { credits: '2.5' } }
    }
    all.push(a)
    const own = more(a)
    if (own !== undefined) return own
    if (!a.key || a.key === 'Bearer wrong') return 401
    if (a.what === 'GET /account') return { available_credits: '1987.5', granted_available_credits: '0', free_usage: { available_credits: '1987.5', daily_credits: '2000' }, unlimited: false, reset_at: '2027-01-01T00:00:00Z' }
    if (a.what === 'POST /read') return String(a.body.query).includes('spoiled') ? 500 : { markdown: '', sources: [{ n: 1, passages: sentences(String(a.body.text), String(a.body.query)) }], usage: { credits: '0' } }
    return 404
  }
  const s = createServer((q, r) => void (async () => {
    const all: Buffer[] = []
    for await (const c of q) all.push(c as Buffer)
    const came = Buffer.concat(all), file = q.headers['content-type'] === 'application/octet-stream'
    const v = answer({ what: `${q.method} ${(q.url ?? '').replace(/^\/api/, '')}`, key: q.headers.authorization ?? '', body: came.length && !file ? JSON.parse(came.toString()) as Record<string, unknown> : {}, ...(file && { file: came }) })
    if (Buffer.isBuffer(v)) { r.writeHead(200, { 'content-type': 'application/octet-stream' }); r.end(v); return }
    const code = typeof v === 'number' ? v : v instanceof No ? v.status : 200
    r.writeHead(code, { 'content-type': 'application/json' })
    r.end(JSON.stringify(typeof v === 'number' ? { error: { type: 'made_up', code: 'made_up', message: 'made up' } } : v instanceof No ? { error: v } : v))
  })().catch(() => r.destroy()))
  await new Promise<void>(go => s.listen(0, '127.0.0.1', go))
  // after a test that failed it holds nothing up
  s.unref()
  return { asked, all, settings: { base_url: `http://127.0.0.1:${(s.address() as AddressInfo).port}/api` }, end: () => { s.close(); s.closeAllConnections() } }
}

/** The private collections that it keeps: their files by name, and of each collection the files that it has now. */
export function vault(): { files: Map<string, Buffer>; indexes: Map<string, { revision: number; files: string[] }>; answer: (a: Asked) => Says | undefined } {
  const files = new Map<string, Buffer>(), indexes = new Map<string, { revision: number; files: string[] }>()
  const answer = (a: Asked): Says | undefined => {
    const [, how, name = '', part, sum = ''] = /^(\w+) \/indexes\/([^/?]+)(\/files)?\/?([^?]*)/.exec(a.what) ?? []
    if (!how) return undefined
    const now = indexes.get(name)
    if (how === 'PUT' && a.file) {
      if (createHash('sha256').update(a.file).digest('hex') !== sum) return new No(400, 'index_file_mismatch')
      files.set(sum, a.file)
      return { sha256: sum }
    }
    if (how === 'PUT') {
      const { base_revision, files: named } = a.body as { base_revision: number; files: string[] }, missing = named.filter(f => !files.has(f))
      if (base_revision !== (now?.revision ?? 0)) return new No(409, 'index_revision_conflict')
      if (missing.length) return new No(409, 'index_files_missing', { missing, missing_count: missing.length })
      indexes.set(name, { revision: base_revision + 1, files: named })
      return { name, revision: base_revision + 1 }
    }
    if (!now) return new No(404, 'index_not_found')
    if (how === 'DELETE') { indexes.delete(name); return { name } }
    if (sum) return files.get(sum) ?? new No(404, 'index_file_not_found')
    return part ? { name, revision: now.revision, encrypted: true, files: now.files.map(f => ({ sha256: f, size_bytes: files.get(f)!.length })) } : { name, revision: now.revision }
  }
  return { files, indexes, answer }
}
