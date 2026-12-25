// How Crowl does with a large folder: how long until all of it is found, how much room and memory that takes, how quick
// a search is then, and how soon it answers after a new start.
//
//   cargo build --release -p crowl-engine
//   node tools/bench/folder.mts 35000 corpus.jsonl…          by words
//   MODELS=folder node tools/bench/folder.mts 1200 …         by meaning too, with the model's files in this folder
//
// Each line of a corpus has a "title" and a "text", as in the sets of BEIR (SciFact, NFCorpus). A file is one of these
// texts with some sentences of another, so that all differ. Everything is kept in a folder of its own and thrown away.
import { execFileSync, spawn } from 'node:child_process'
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

const [many = '35000', ...sets] = process.argv.slice(2), N = Number(many), models = process.env.MODELS
const engine = process.env.ENGINE ?? resolve(import.meta.dirname, '../../target/release', process.platform === 'win32' ? 'crowl-engine.exe' : 'crowl-engine')
const wait = (ms: number) => new Promise(go => setTimeout(go, ms))
const texts = sets.flatMap(s => readFileSync(s, 'utf8').trim().split('\n').map(l => JSON.parse(l) as { title: string; text: string }))
if (!texts.length) throw new Error('Name at least one corpus.jsonl.')
// the same "chance" each time, so that two runs measure the same
let seed = 7
const some = (n: number) => (seed = (seed * 1103515245 + 12345) % 2147483648) % n

const at = mkdtempSync(join(tmpdir(), 'crowl-folder-')), data = join(at, 'data')
mkdirSync(join(data, 'models'), { recursive: true })
if (models) for (const f of readdirSync(models)) symlinkSync(resolve(models, f), join(data, 'models', f))
let bytes = 0
for (let i = 0; i < N; i++) {
  const dir = join(at, 'files', String(Math.floor(i / 1000)), String(Math.floor(i / 100)))
  if (i % 100 === 0) mkdirSync(dir, { recursive: true })
  const a = texts[i % texts.length]!, b = texts[some(texts.length)]!
  const s = `${a.title} ${i}\n\n${a.text}\n\n${b.text.split('. ').slice(0, 1 + some(6)).join('. ')}.\n`
  bytes += Buffer.byteLength(s)
  writeFileSync(join(dir, `${a.title.replace(/[^\w ]/g, '').slice(0, 60).trim() || 'Text'} ${i}.txt`), s)
}
console.log(`${N} files, ${mb(bytes)}`)
writeFileSync(join(data, 'settings.json'), JSON.stringify({ files: { folders: [join(at, 'files')], apps: false }, labels: { with: 'off' }, ...(models ? {} : { meaning: { with: 'off' } }) }))

interface Status { items: number; passages: number; reading: boolean; waiting: { words: number; vectors: number }; size: Record<string, number>; model: { state: string; error: string; missing: string[] } }
function mb(n: number) { return `${(n / 1e6).toFixed(1)} MB` }
const sizes = (s: Status) => Object.entries(s.size).filter(x => x[1] > 0).map(([k, v]) => `${k} ${mb(v)}`).join(', ')
async function start() {
  rmSync(join(data, 'engine.json'), { force: true })
  const from = Date.now(), p = spawn(engine, ['--data', data, 'serve'], { stdio: 'ignore', env: { ...process.env, CROWL_KEYS: 'here' } })
  while (!existsSync(join(data, 'engine.json'))) await wait(10)
  await wait(20)
  const door = JSON.parse(readFileSync(join(data, 'engine.json'), 'utf8')) as { port: number; token: string }
  const ask = async <T,>(path: string, body?: object) => (await fetch(`http://127.0.0.1:${door.port}${path}`, { headers: { authorization: `Bearer ${door.token}`, 'content-type': 'application/json' }, ...(body ? { method: 'POST', body: JSON.stringify(body) } : {}) })).json() as Promise<T>
  return {
    ask, since: () => (Date.now() - from) / 1000,
    memory: () => (process.platform === 'win32' ? 0 : Number(execFileSync('ps', ['-o', 'rss=', '-p', String(p.pid)], { encoding: 'utf8' })) * 1024),
    end: () => new Promise<unknown>(go => { if (p.exitCode !== null) go(0); else { p.once('exit', go); p.kill('SIGTERM') } }),
  }
}

const words = [...new Set(texts.slice(0, 400).flatMap(t => t.title.split(/\W+/)).filter(w => w.length > 4))]
const word = () => words[some(words.length)]!
const questions: [string, () => string][] = [['one word', word], ['the start of a word', () => word().slice(0, 3)], ['four words', () => Array.from({ length: 4 }, word).join(' ')]]

let e = await start(), most = 0, words_after = 0
try {
  for (;; await wait(200)) {
    const s = await e.ask<Status>('/v1/status')
    most = Math.max(most, e.memory())
    if (models && (s.model.missing.length || s.model.error)) throw new Error(`The model cannot be used: ${s.model.error || `${s.model.missing.join(', ')} is not in ${models}`}`)
    if (s.items < N || s.reading || s.waiting.words) continue
    words_after ||= e.since()
    if (!s.waiting.vectors) break
  }
  console.log(`all found by words after ${words_after.toFixed(1)} s${models ? `, by meaning after ${e.since().toFixed(1)} s` : ''}; at most ${mb(most)} of memory${models ? ', without the model' : ''}`)
  await e.ask('/v1/tidy', {})
  const s = await e.ask<Status>('/v1/status')
  console.log(`kept, once tidied: ${s.passages} passages; ${sizes(s)}`)
  for (const [name, q] of questions) {
    const ms: number[] = []
    for (let i = 0; i < 100; i++) {
      const text = q(), t = performance.now()
      await e.ask('/v1/search', { text, typing: true, limit: 60 })
      ms.push(performance.now() - t)
    }
    ms.sort((a, b) => a - b)
    console.log(`a search for ${name}: ${ms[50]!.toFixed(1)} ms (slowest twentieth ${ms[95]!.toFixed(1)})`)
  }
  await e.end()

  e = await start()
  await e.ask('/v1/search', { text: words[0], typing: true })
  console.log(`started again: the first answer after ${(e.since() * 1000).toFixed(0)} ms`)
  // it has begun to look over the files by now, and is done when it says so twice
  for (let done = 0; done < 2; await wait(200)) { const s = await e.ask<Status>('/v1/status'); done = s.reading || s.waiting.words ? 0 : done + 1 }
  console.log(`all files looked over for changes after ${(e.since() - 0.4).toFixed(1)} s; ${mb(e.memory())} of memory`)
} finally {
  await e.end()
  rmSync(at, { recursive: true, force: true })
}
