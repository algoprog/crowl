// Lays out in `bundle/` what goes into the app beside its own pages: the engine, the PDF library, and the licences of
// all that is in it. Ends when something has a licence that Crowler cannot take in.
//   node bundle.ts [Rust target, such as x86_64-pc-windows-msvc]
import { execFileSync } from 'node:child_process'
import { cpSync, mkdirSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { dirname, join, relative } from 'node:path'
import { letters, pdfium, thisComputer } from './parts.ts'

const root = join(import.meta.dirname, '..'), to = join(import.meta.dirname, 'bundle')
const here = thisComputer()
const target = process.argv[2] ?? here
/** Licences that fit AGPL-3.0. */
const FIT = new Set(['MIT', 'MIT-0', 'Apache-2.0', 'BSD-2-Clause', 'BSD-3-Clause', '0BSD', 'MPL-2.0', 'ISC', 'Zlib', 'BSL-1.0', 'Unicode-3.0', 'Unicode-DFS-2016', 'CC0-1.0', 'Unlicense', 'CDLA-Permissive-2.0', 'OpenSSL', 'AGPL-3.0-only'])

/** "(MIT OR Apache-2.0) AND Unicode-3.0": of one side of OR, and of both sides of AND, all must fit. */
function fits(licence: string): boolean {
  const words = licence.replaceAll('/', ' OR ').match(/[()]|[^\s()]+/g) ?? []
  let i = 0
  const one = (): boolean => {
    if (words[i] === '(') { i++; const v = either(); i++; return v }
    const v = FIT.has(words[i++] ?? '')
    // an exception only allows more
    if (words[i] === 'WITH') i += 2
    return v
  }
  const all = (): boolean => { let v = one(); while (words[i] === 'AND') { i++; v = one() && v } return v }
  const either = (): boolean => { let v = all(); while (words[i] === 'OR') { i++; v = all() || v } return v }
  return either() && i >= words.length
}

interface Work { name: string; licence: string; texts: string[]; by?: string }
const isLicence = /^(licen[cs]e|copying|copyright|notice|unlicense)([-_.].*)?$/i
/** The licence texts in a folder, and in those of the work of others it brings along. */
function texts(at: string, deep = 3): string[] {
  return readdirSync(at, { withFileTypes: true }).flatMap(f => {
    const p = join(at, f.name)
    if (f.isFile() && isLicence.test(f.name) && statSync(p).size < 400_000) return [readFileSync(p, 'utf8').replace(/\r/g, '').trim()]
    if (f.isDirectory() && (deep > 0 || /^licen[cs]es$/i.test(f.name)) && !/^(tests?|examples?|benches|docs|node_modules|target|\..*)$/i.test(f.name)) return texts(p, deep - 1)
    return []
  })
}

interface Meta { packages: { id: string; name: string; version: string; license: string | null; authors: string[]; manifest_path: string }[]; resolve: { nodes: { id: string; deps: { pkg: string; dep_kinds: { kind: string | null }[] }[] }[] } }
function rust(): Work[] {
  const m = JSON.parse(execFileSync('cargo', ['metadata', '--format-version', '1', '--locked', '--filter-platform', target], { cwd: root, encoding: 'utf8', maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'inherit'] })) as Meta
  const by = new Map(m.packages.map(p => [p.id, p])), nodes = new Map(m.resolve.nodes.map(n => [n.id, n]))
  const seen = new Set<string>(), left = [m.packages.find(p => p.name === 'crowler-engine')!.id]
  for (let id = left.pop(); id; id = left.pop()) {
    if (seen.has(id)) continue
    seen.add(id)
    // what only helps to build is not in the app
    left.push(...nodes.get(id)!.deps.filter(d => d.dep_kinds.some(k => k.kind === null)).map(d => d.pkg))
  }
  return [...seen].map(id => by.get(id)!).filter(p => !p.name.startsWith('crowler-')).map(p => ({ name: `${p.name} ${p.version}`, licence: p.license ?? '', texts: texts(dirname(p.manifest_path)), by: p.authors.map(a => a.replace(/\s*<.*>/, '')).join(', ') }))
}
/** What the pages are built with; the rest of `node_modules` only builds. */
const web = (): Work[] => ['react', 'react-dom', 'scheduler'].map(n => {
  const at = join(import.meta.dirname, 'node_modules', n), p = JSON.parse(readFileSync(join(at, 'package.json'), 'utf8')) as { version: string; license: string }
  return { name: `${n} ${p.version}`, licence: p.license, texts: texts(at, 0) }
})

/** The libraries that a Windows program asks the system for. */
function libraries(b: Buffer): string[] {
  const pe = b.readUInt32LE(0x3c), head = pe + 24, dirs = head + (b.readUInt16LE(head) === 0x20b ? 112 : 96)
  const parts = Array.from({ length: b.readUInt16LE(pe + 6) }, (_, i) => head + b.readUInt16LE(pe + 20) + 40 * i).map(p => ({ at: b.readUInt32LE(p + 12), size: b.readUInt32LE(p + 16), raw: b.readUInt32LE(p + 20) }))
  const place = (at: number) => { const p = parts.find(p => at >= p.at && at < p.at + p.size)!; return at - p.at + p.raw }
  const out = []
  for (let p = place(b.readUInt32LE(dirs + 8)); b.readUInt32LE(p + 12); p += 20) { const q = place(b.readUInt32LE(p + 12)); out.push(b.toString('latin1', q, b.indexOf(0, q))) }
  return out
}
/** What a system must have for the engine to run on it, where that is more than any of its kind has. */
function needs(b: Buffer): string {
  if (target.includes('windows')) {
    // its media libraries are missing in some editions
    const more = libraries(b).filter(l => /^(vcruntime|msvcp|vcomp|lib|mf)/i.test(l))
    if (more.length) throw new Error(`The engine needs ${more.join(', ')}, which not every new Windows has.`)
  }
  if (!target.includes('linux')) return ''
  const all = [...b.toString('latin1').matchAll(/GLIBC_2\.(\d+)/g)].map(m => Number(m[1]))
  return `, for a Linux with glibc 2.${Math.max(...all)} or newer`
}

rmSync(to, { recursive: true, force: true })
mkdirSync(join(to, 'engine'), { recursive: true })
mkdirSync(join(to, 'licences'))
// Microsoft's runtime goes into the engine: a new Windows comes without it
const env = target.endsWith('-msvc') ? { ...process.env, RUSTFLAGS: `${process.env.RUSTFLAGS ?? ''} -C target-feature=+crt-static`.trim(), LLAMA_STATIC_CRT: '1', CMAKE_MSVC_RUNTIME_LIBRARY: 'MultiThreaded' } : process.env
execFileSync('cargo', ['build', '--release', '--locked', '-p', 'crowler-engine', ...(target === here ? [] : ['--target', target])], { cwd: root, stdio: 'inherit', env })
const engine = target.includes('windows') ? 'crowler-engine.exe' : 'crowler-engine'
cpSync(join(root, 'target', target === here ? '' : target, 'release', engine), join(to, 'engine', engine))
const needed = needs(readFileSync(join(to, 'engine', engine)))

const all: Work[] = [...rust(), ...web(), { name: 'pdfium', licence: 'BSD-3-Clause AND Apache-2.0', texts: await pdfium(target, join(to, 'engine')) }]
if (await letters(target, join(to, 'engine', 'letters'))) all.push({ name: 'PP-OCRv6 (tiny)', licence: 'Apache-2.0', texts: [], by: 'the PaddlePaddle authors' })
all.sort((a, b) => a.name.localeCompare(b.name))
const bad = all.filter(w => !fits(w.licence))
if (bad.length) throw new Error(`These do not fit Crowler’s licence, or say nothing of theirs:\n${bad.map(w => `  ${w.name}: ${w.licence || 'none'}`).join('\n')}`)
// the same text is printed once, under all that come with it
const by = new Map<string, string[]>()
for (const w of all) for (const t of new Set(w.texts)) by.set(t, [...(by.get(t) ?? []), w.name])
writeFileSync(join(to, 'licences', 'Others in Crowler.txt'), [
  'Crowler is built on the work of many others. This is what is in it, and under which licence.',
  all.map(w => `${w.name}: ${w.licence}${w.texts.length ? '' : ` (comes without its text: the usual one holds, copyright ${w.by || 'its authors'})`}`).join('\n'),
  'Not in Crowler, but downloaded by it when it first starts: jina-embeddings-v5.1-omni-nano, by Jina AI, with which it searches by meaning. It is for non-commercial use, under CC BY-NC 4.0 (https://creativecommons.org/licenses/by-nc/4.0/).',
  'Not in Crowler either, but downloaded by it when a private collection is first kept or added: naget-local, by Naget, which encrypts it. It is not free software. Its licence comes with it: https://www.npmjs.com/package/@naget/local-darwin-arm64',
  ...[...by].map(([t, of]) => `${'='.repeat(100)}\n${of.join(', ')}\n${'='.repeat(100)}\n\n${t}`),
].join('\n\n') + '\n')
for (const f of ['LICENSE', 'NOTICE']) cpSync(join(root, f), join(to, 'licences', f === 'LICENSE' ? 'Crowler.txt' : 'Crowler, more terms.txt'))
console.log(`${relative(root, to)}: the engine for ${target}${needed}, the PDF library, and the licences of ${all.length} works`)
