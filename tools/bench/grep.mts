// How long `crowler grep` takes in a folder, beside ripgrep and grep, as a coding agent calls them: a program for each
// question, from its start to its last line. That Crowler says the same as ripgrep is looked at each time.
//
//   cargo build --release -p crowler-engine
//   node tools/bench/grep.mts FOLDER                 RG=/path/to/rg for another ripgrep, GREP=1 to try grep as well
//
// The folder is only read. What Crowler learns of it goes into a folder of its own and is thrown away.
import { spawnSync } from 'node:child_process'
import { mkdtempSync, rmSync, statSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join, resolve } from 'node:path'

const folder = process.argv[2]
if (!folder) throw new Error('Name a folder.')
const engine = process.env.ENGINE ?? resolve(import.meta.dirname, '../../target/release', process.platform === 'win32' ? 'crowler-engine.exe' : 'crowler-engine')
const TIMES = 7
const ASKED = [
  ['-n', 'PhantomData'],
  ['-n', 'unsafe impl'],
  ['-l', 'fn poll_next'],
  ['-n', 'zstd_compress_block'],
  ['-n', 'no_such_word_anywhere'],
  ['-n', '-i', 'TODO: remove'],
  ['-n', '-w', 'Waker'],
  ['-n', 'fn (new|with)_capacity\\('],
  ['-n', 'impl.*Iterator for'],
  ['-n', '-trust', 'struct [A-Z]\\w+Error'],
  ['-n', '-g', '*.toml', 'proc-macro = true'],
]

const data = mkdtempSync(join(tmpdir(), 'crowler-grep-'))
const run = (program: string, args: string[]) => {
  const from = performance.now()
  const r = spawnSync(program, args, { cwd: folder, stdio: ['ignore', 'pipe', 'ignore'], maxBuffer: 1 << 30 })
  if (r.error) throw r.error
  return { ms: performance.now() - from, out: r.stdout.toString('latin1') }
}
const median = (all: number[]) => all.sort((a, b) => a - b)[all.length >> 1]!
const lines = (s: string) => s.split('\n').filter(Boolean).sort()
const ours = (args: string[]) => run(engine, ['--data', data, 'grep', ...args])
const rg = (args: string[]) => run(process.env.RG ?? 'rg', args)

console.log(`the first, which reads all: ${ours(ASKED[4]!).ms.toFixed(0)} ms. It then keeps ${(statSync(join(data, 'grep.db')).size / 1e6).toFixed(1)} MB`)
console.log(`${''.padEnd(40)}${['lines', 'crowler', 'rg', ...(process.env.GREP ? ['grep'] : [])].map(h => h.padStart(9)).join('')}`)
for (const args of ASKED) {
  const [a, b, same]: [number[], number[], boolean[]] = [[], [], []]
  let n = 0
  // by turns, so that what else the computer does falls on both
  for (let i = 0; i < TIMES; i++) {
    const [x, y] = [ours(args), rg(args)]
    a.push(x.ms); b.push(y.ms)
    const [p, q] = [lines(x.out), lines(y.out)]
    n = p.length
    same.push(p.length === q.length && p.every((l, k) => l === q[k]))
  }
  // grep knows no kinds of files
  const g = process.env.GREP && !args.some(x => /^-[tg]/.test(x)) ? run('grep', ['-rIE', ...args, '.']).ms : undefined
  console.log(`${args.join(' ').padEnd(40)}${[String(n), median(a).toFixed(0), median(b).toFixed(0), ...(process.env.GREP ? [g?.toFixed(0) ?? ''] : [])].map(x => x.padStart(9)).join('')}${same.every(Boolean) ? '' : '   not the same lines'}`)
}
rmSync(data, { recursive: true })
