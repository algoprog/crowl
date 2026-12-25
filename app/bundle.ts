// Lays out in `bundle/` what goes into the app beside its own pages: the engine, the PDF library, and the licences of
// all that is in it. Ends when something has a licence that Crowl cannot take in.
//   node bundle.ts [Rust target, such as x86_64-pc-windows-msvc]
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, relative } from 'node:path'

const root = join(import.meta.dirname, '..'), to = join(import.meta.dirname, 'bundle')
const here = /^host: (.*)$/m.exec(execFileSync('rustc', ['-vV'], { encoding: 'utf8' }))![1]!
const target = process.argv[2] ?? here
/** Windows has one of its own. Git's may come first there, and takes the "D:" of a path for another computer. */
const tar = process.platform === 'win32' ? join(process.env.SystemRoot ?? 'C:\\Windows', 'System32', 'tar.exe') : 'tar'

/** Built by github.com/bblanchon/pdfium-binaries, without what would run scripts in a PDF. */
const PDFIUM = 'chromium/8230'
const PDFIUMS: Record<string, [name: string, sha256: string, file: string]> = {
  'aarch64-apple-darwin': ['mac-arm64', 'ff40366e606f1e8fc60a1bc263794f386ec6ce0c891f714d87f2e7c38e324110', 'lib/libpdfium.dylib'],
  'x86_64-apple-darwin': ['mac-x64', '2904d29403216a75542c0aa4e3a93854962f46d1ec5cbbc1dac4dd5a4c817a0d', 'lib/libpdfium.dylib'],
  'x86_64-pc-windows-msvc': ['win-x64', '87e9e231c61305fb571cd18e2fa19f9d95a2f3604bd2214a82153da9bfaebdfa', 'bin/pdfium.dll'],
  'aarch64-pc-windows-msvc': ['win-arm64', '30d2aa5c8f29a75bb3cb4c722c41231b4c81eb0712125f1fc36a19d08e6d5fe9', 'bin/pdfium.dll'],
  'x86_64-unknown-linux-gnu': ['linux-x64', 'c6574db9540041abed514ec5ab51a764a281b9c36bee764b81397ac39ead63a8', 'lib/libpdfium.so'],
  'aarch64-unknown-linux-gnu': ['linux-arm64', '2aa7b6864f8640a3d529ccbb9658c57c43a95eb311e0e6eafcf663dd44ae5842', 'lib/libpdfium.so'],
}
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
  const seen = new Set<string>(), left = [m.packages.find(p => p.name === 'crowl-engine')!.id]
  for (let id = left.pop(); id; id = left.pop()) {
    if (seen.has(id)) continue
    seen.add(id)
    // what only helps to build is not in the app
    left.push(...nodes.get(id)!.deps.filter(d => d.dep_kinds.some(k => k.kind === null)).map(d => d.pkg))
  }
  return [...seen].map(id => by.get(id)!).filter(p => !p.name.startsWith('crowl-')).map(p => ({ name: `${p.name} ${p.version}`, licence: p.license ?? '', texts: texts(dirname(p.manifest_path)), by: p.authors.map(a => a.replace(/\s*<.*>/, '')).join(', ') }))
}
/** What the pages are built with; the rest of `node_modules` only builds. */
const web = (): Work[] => ['react', 'react-dom', 'scheduler'].map(n => {
  const at = join(import.meta.dirname, 'node_modules', n), p = JSON.parse(readFileSync(join(at, 'package.json'), 'utf8')) as { version: string; license: string }
  return { name: `${n} ${p.version}`, licence: p.license, texts: texts(at, 0) }
})

async function pdfium(): Promise<string[]> {
  const [name, sum, file] = PDFIUMS[target] ?? (() => { throw new Error(`There is no PDF library for ${target}.`) })()
  const kept = join(root, 'target', `pdfium-${name}-${sum.slice(0, 12)}.tgz`)
  if (!existsSync(kept)) {
    const r = await fetch(`https://github.com/bblanchon/pdfium-binaries/releases/download/${encodeURIComponent(PDFIUM)}/pdfium-${name}.tgz`)
    if (!r.ok) throw new Error(`The PDF library could not be fetched: ${r.status}`)
    writeFileSync(kept, Buffer.from(await r.arrayBuffer()))
  }
  if (createHash('sha256').update(readFileSync(kept)).digest('hex') !== sum) { rmSync(kept); throw new Error('The PDF library is not the one that was expected.') }
  const at = mkdtempSync(join(tmpdir(), 'pdfium-'))
  try {
    execFileSync(tar, ['-xzf', kept, '-C', at])
    cpSync(join(at, file), join(to, 'engine', file.split('/').at(-1)!))
    return readdirSync(join(at, 'licenses')).map(f => `${f}\n\n${readFileSync(join(at, 'licenses', f), 'utf8').replace(/\r/g, '').trim()}`)
  } finally { rmSync(at, { recursive: true }) }
}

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
    const more = libraries(b).filter(l => /^(vcruntime|msvcp|vcomp|lib)/i.test(l))
    if (more.length) throw new Error(`The engine needs ${more.join(', ')}, which a new Windows does not have.`)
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
execFileSync('cargo', ['build', '--release', '--locked', '-p', 'crowl-engine', ...(target === here ? [] : ['--target', target])], { cwd: root, stdio: 'inherit', env })
const engine = target.includes('windows') ? 'crowl-engine.exe' : 'crowl-engine'
cpSync(join(root, 'target', target === here ? '' : target, 'release', engine), join(to, 'engine', engine))
const needed = needs(readFileSync(join(to, 'engine', engine)))

const all: Work[] = [...rust(), ...web(), { name: 'pdfium', licence: 'BSD-3-Clause AND Apache-2.0', texts: await pdfium() }].sort((a, b) => a.name.localeCompare(b.name))
const bad = all.filter(w => !fits(w.licence))
if (bad.length) throw new Error(`These do not fit Crowl’s licence, or say nothing of theirs:\n${bad.map(w => `  ${w.name}: ${w.licence || 'none'}`).join('\n')}`)
// the same text is printed once, under all that come with it
const by = new Map<string, string[]>()
for (const w of all) for (const t of new Set(w.texts)) by.set(t, [...(by.get(t) ?? []), w.name])
writeFileSync(join(to, 'licences', 'Others in Crowl.txt'), [
  'Crowl is built on the work of many others. This is what is in it, and under which licence.',
  all.map(w => `${w.name}: ${w.licence}${w.texts.length ? '' : ` (comes without its text: the usual one holds, copyright ${w.by || 'its authors'})`}`).join('\n'),
  'Not in Crowl, but downloaded by it when it first starts: jina-embeddings-v5.1-omni-nano, by Jina AI, with which it searches by meaning. It is for non-commercial use, under CC BY-NC 4.0 (https://creativecommons.org/licenses/by-nc/4.0/).',
  ...[...by].map(([t, of]) => `${'='.repeat(100)}\n${of.join(', ')}\n${'='.repeat(100)}\n\n${t}`),
].join('\n\n') + '\n')
for (const f of ['LICENSE', 'NOTICE']) cpSync(join(root, f), join(to, 'licences', f === 'LICENSE' ? 'Crowl.txt' : 'Crowl, more terms.txt'))
console.log(`${relative(root, to)}: the engine for ${target}${needed}, the PDF library, and the licences of ${all.length} works`)
