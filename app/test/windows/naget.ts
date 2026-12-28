import { createServer } from 'node:http'
import type { AddressInfo } from 'node:net'

export interface Looked { query: string; depth: string; target_results: number; freshness?: { after?: string; before?: string }; /** The key that came along. */ key: string }
/** Stands in for Naget: `find` says which pages there are for some words, or with which number it refuses. */
export async function naget(find: (query: string) => object[] | number): Promise<{ settings: { base_url: string }; asked: Looked[]; end(): void }> {
  const asked: Looked[] = []
  const s = createServer((q, r) => void (async () => {
    let body = ''
    for await (const c of q) body += c
    const v = JSON.parse(body) as Looked, found = find(v.query)
    asked.push({ ...v, key: q.headers.authorization ?? '' })
    const [code, answer] = typeof found === 'number' ? [found, { error: { type: 'made_up', code: 'made_up', message: 'made up' } }] : [200, { id: 'a', status: 'succeeded', data: found, usage: { credits: '2.5' } }]
    r.writeHead(code, { 'content-type': 'application/json' })
    r.end(JSON.stringify(answer))
  })().catch(() => r.destroy()))
  await new Promise<void>(go => s.listen(0, '127.0.0.1', go))
  // after a test that failed it holds nothing up
  s.unref()
  return { asked, settings: { base_url: `http://127.0.0.1:${(s.address() as AddressInfo).port}/api` }, end: () => { s.close(); s.closeAllConnections() } }
}
