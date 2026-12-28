import { createServer } from 'node:http'
import type { AddressInfo } from 'node:net'

export interface Said { role: string; content: string | { type: string; text?: string }[] }
/** Stands in for a language model, with the form most servers speak: `answer` says what it replies, given the last message. */
export async function model(answer: (last: string, all: Said[]) => string): Promise<{ settings: object; asked: Said[][]; end(): void }> {
  const asked: Said[][] = []
  const s = createServer((q, r) => void (async () => {
    let body = ''
    for await (const c of q) body += c
    if (q.url?.endsWith('/models')) { r.writeHead(200, { 'content-type': 'application/json' }); r.end(JSON.stringify({ data: [{ id: 'made-up' }] })); return }
    const v = JSON.parse(body) as { messages: Said[]; stream?: boolean }, last = v.messages.at(-1)!.content
    asked.push(v.messages)
    const text = answer(typeof last === 'string' ? last : last.map(p => p.text ?? '').join('\n'), v.messages)
    if (!v.stream) { r.writeHead(200, { 'content-type': 'application/json' }); r.end(JSON.stringify({ choices: [{ message: { content: text } }] })); return }
    r.writeHead(200, { 'content-type': 'text/event-stream' })
    for (const w of text.match(/\s*\S+/g) ?? []) { r.write(`data: ${JSON.stringify({ choices: [{ delta: { content: w } }] })}\n\n`); await new Promise(go => setTimeout(go, 3)) }
    r.end('data: [DONE]\n\n')
  })().catch(() => r.destroy()))
  await new Promise<void>(go => s.listen(0, '127.0.0.1', go))
  // after a test that failed it holds nothing up
  s.unref()
  return { asked, settings: { on: true, service: 'other', base_url: `http://127.0.0.1:${(s.address() as AddressInfo).port}/v1`, model: 'made-up' }, end: () => { s.close(); s.closeAllConnections() } }
}
