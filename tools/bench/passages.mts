// How well long documents are found when they are cut into passages of a given length, through the whole engine.
//
//   cargo build --release -p crowl-engine
//   MODELS=folder node tools/bench/passages.mts SET 1400     SET holds corpus.jsonl, queries.jsonl and qrels.jsonl
//
// The sets are those of LongEmbed: each question belongs to one document. Every document becomes a text file with a name
// that says nothing. The questions are asked three times: compared by words, by meaning, and by both as Crowl does.
// The place of the right document gives each question its score (nDCG@10: 1 when it comes first, 0 below the tenth).
// DOCS=20 takes only so many documents. KEEP=folder keeps the index there, or asks the one that is there already: for
// trying another ENGINE on it. $HYDOR_RUN_DIR/scores.jsonl gets the score of each question.
import { spawn } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync, utimesSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

const [set = '', passage = '1400'] = process.argv.slice(2), models = process.env.MODELS ?? '', docs = Number(process.env.DOCS ?? 1e9)
const engine = process.env.ENGINE ?? resolve(import.meta.dirname, '../../target/release', process.platform === 'win32' ? 'crowl-engine.exe' : 'crowl-engine')
const wait = (ms: number) => new Promise(go => setTimeout(go, ms))
const lines = <T,>(f: string) => readFileSync(join(set, f), 'utf8').trim().split('\n').map(l => JSON.parse(l) as T)
const corpus = lines<{ doc_id: string; text: string }>('corpus.jsonl').slice(0, docs), name = new Map(corpus.map((d, i) => [d.doc_id, `d${i}.${/^\s*<(!doctype|html)/i.test(d.text) ? 'html' : 'txt'}`]))
const right = new Map(lines<{ qid: string; doc_id: string }>('qrels.jsonl').map(r => [r.qid, name.get(r.doc_id)]))
const questions = lines<{ qid: string; text: string }>('queries.jsonl').filter(q => right.get(q.qid))

const keep = process.env.KEEP && resolve(process.env.KEEP), at = keep || mkdtempSync(join(tmpdir(), 'crowl-passages-')), data = join(at, 'data'), files = join(at, 'files')
const clean = () => { if (!keep) rmSync(at, { recursive: true, force: true }) }
if (!existsSync(join(data, 'settings.json'))) {
  mkdirSync(join(data, 'models'), { recursive: true })
  mkdirSync(files)
  for (const f of readdirSync(models)) symlinkSync(resolve(models, f), join(data, 'models', f))
  for (const d of corpus) {
    const f = join(files, name.get(d.doc_id)!)
    writeFileSync(f, d.text)
    // all equally new, so that only what is in them counts
    utimesSync(f, 1.7e9, 1.7e9)
  }
  writeFileSync(join(data, 'settings.json'), JSON.stringify({ files: { folders: [files], apps: false }, labels: { with: 'off' }, indexing: { passage: Number(passage), speed: 'fast' } }))
}
rmSync(join(data, 'engine.json'), { force: true })

interface Status { items: number; passages: number; reading: boolean; waiting: { words: number; vectors: number }; size: Record<string, number>; model: { state: string; error: string; missing: string[] } }
const p = spawn(engine, ['--data', data, 'serve'], { stdio: 'ignore', env: { ...process.env, CROWL_KEYS: 'here' } })
const ended = new Promise<unknown>(go => p.once('exit', go))
for (const s of ['SIGINT', 'SIGTERM'] as const) process.once(s, () => { p.kill('SIGTERM'); clean(); process.exit(1) })
try {
  while (!existsSync(join(data, 'engine.json'))) { if (p.exitCode !== null) throw new Error('The engine ended.'); await wait(20) }
  await wait(50)
  const door = JSON.parse(readFileSync(join(data, 'engine.json'), 'utf8')) as { port: number; token: string }
  const ask = async <T,>(path: string, body?: object, method = body ? 'POST' : 'GET') => {
    const r = await fetch(`http://127.0.0.1:${door.port}${path}`, { method, headers: { authorization: `Bearer ${door.token}`, 'content-type': 'application/json' }, ...(body ? { body: JSON.stringify(body) } : {}) })
    if (!r.ok) throw new Error(`${path}: ${r.status} ${await r.text()}`)
    return await r.json() as T
  }

  const from = Date.now()
  let s = await ask<Status>('/v1/status'), told = 0, begun = 0
  for (; ; await wait(500), s = await ask<Status>('/v1/status')) {
    if (s.model.missing.length || s.model.error) throw new Error(`The model cannot be used: ${s.model.error || `${s.model.missing.join(', ')} is not in ${models}`}`)
    const all = s.items === corpus.length && !s.reading && !s.waiting.words
    if (all && !begun) begun = Date.now()
    if (all && !s.waiting.vectors) break
    if (all && Date.now() - told > 10_000) { told = Date.now(); console.log(`step ${s.passages - s.waiting.vectors}/${s.passages}`) }
  }
  const learned = (Date.now() - begun) / 1000
  await ask('/v1/tidy', {})
  s = await ask<Status>('/v1/status')
  console.log(`passage=${passage} documents=${corpus.length} questions=${questions.length} passages=${s.passages} learned_seconds=${learned.toFixed(1)} read_seconds=${((begun - from) / 1000).toFixed(1)} index_mb=${(Object.values(s.size).reduce((a, b) => a + b, 0) / 1e6).toFixed(2)}`)
  console.log(`sizes: ${JSON.stringify(s.size)}`)

  const scores = new Map<string, Record<string, number>>(questions.map(q => [q.qid, {}]))
  for (const [way, ranking] of [['words', { words: 1, meaning: 0 }], ['meaning', { words: 0, meaning: 1 }], ['both', { words: 1, meaning: 1 }]] as const) {
    await ask('/v1/settings', { ranking }, 'PATCH')
    let sum = 0, first = 0, half = 0, none = 0
    for (const q of questions) {
      const a = await ask<{ results: { item: { title: string } }[]; took: number[] }>('/v1/search', { text: q.text, limit: 10 })
      if (way !== 'words' && a.took[1]! < 0) half++
      const place = a.results.findIndex(r => r.item.title === right.get(q.qid)), score = place < 0 ? 0 : 1 / Math.log2(place + 2)
      sum += score
      if (place === 0) first++
      if (!a.results.length) none++
      scores.get(q.qid)![way] = score
    }
    if (half) throw new Error(`${half} questions were compared by words only: the model did not answer in time.`)
    console.log(`${way}_ndcg10=${(sum / questions.length).toFixed(4)} ${way}_first=${(first / questions.length).toFixed(4)} ${way}_none=${none}`)
  }
  if (process.env.HYDOR_RUN_DIR) writeFileSync(join(process.env.HYDOR_RUN_DIR, 'scores.jsonl'), [...scores].map(([id, x]) => JSON.stringify({ id, words_ndcg10: x['words'], meaning_ndcg10: x['meaning'], both_ndcg10: x['both'] })).join('\n') + '\n')
} finally {
  p.kill('SIGTERM')
  await ended
  clean()
}
