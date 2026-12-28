// What Crowler brings along that others have built: the PDF library, and, but on a Mac, which has one of its own, the
// reader of words in pictures. Fetched once, kept in `target/`, and checked to be what was expected.
//   node parts.ts       lays them out in `.dev/`, where the tests of the engine look for them
import { execFileSync } from 'node:child_process'
import { createHash } from 'node:crypto'
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { dirname, join, relative } from 'node:path'

const root = join(import.meta.dirname, '..')
/** The kind of computer this is, as Rust calls it. */
export const thisComputer = () => /^host: (.*)$/m.exec(execFileSync('rustc', ['-vV'], { encoding: 'utf8' }))![1]!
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
/** PP-OCRv6, the smallest of it: a model that finds lines of text in a picture, and one that reads a line. */
const LETTERS: [file: string, from: string, sha256: string][] = [
  ['find.onnx', 'PP-OCRv6_tiny_det_onnx/resolve/2ba1506c0380b8f0b03dd142459aac66d4421f6c/inference.onnx', '193bab7a04fca699a6c82e6abb5b81bdb28177f0abd4062552b04908dafb19f8'],
  ['read.onnx', 'PP-OCRv6_tiny_rec_onnx/resolve/2612ab37152ae0a677521bae4e1e3d4fb4cf7c30/inference.onnx', '9ef676d6ed3c88256a2d92c640c44f25b0c40947e111b14b8be8f594091563e6'],
  ['read.yml', 'PP-OCRv6_tiny_rec_onnx/resolve/2612ab37152ae0a677521bae4e1e3d4fb4cf7c30/inference.yml', '66170210bad538e83fff3c4a3867e547d6bf20b50d64b20347c4b913f3034ea1'],
]

/** Where a file from the web is kept here. */
async function fetched(what: string, from: string, sum: string, name: string): Promise<string> {
  const kept = join(root, 'target', name)
  if (!existsSync(kept)) {
    const r = await fetch(from)
    if (!r.ok) throw new Error(`${what} could not be fetched: ${r.status}`)
    mkdirSync(dirname(kept), { recursive: true })
    writeFileSync(kept, Buffer.from(await r.arrayBuffer()))
  }
  if (createHash('sha256').update(readFileSync(kept)).digest('hex') !== sum) { rmSync(kept); throw new Error(`${what} is not what was expected.`) }
  return kept
}

/** Puts the PDF library into `to`. Its licences. */
export async function pdfium(target: string, to: string): Promise<string[]> {
  const [name, sum, file] = PDFIUMS[target] ?? (() => { throw new Error(`There is no PDF library for ${target}.`) })()
  const kept = await fetched('The PDF library', `https://github.com/bblanchon/pdfium-binaries/releases/download/${encodeURIComponent(PDFIUM)}/pdfium-${name}.tgz`, sum, `pdfium-${name}-${sum.slice(0, 12)}.tgz`)
  const at = mkdtempSync(join(tmpdir(), 'pdfium-'))
  try {
    execFileSync(tar, ['-xzf', kept, '-C', at])
    mkdirSync(to, { recursive: true })
    cpSync(join(at, file), join(to, file.split('/').at(-1)!))
    return readdirSync(join(at, 'licenses')).map(f => `${f}\n\n${readFileSync(join(at, 'licenses', f), 'utf8').replace(/\r/g, '').trim()}`)
  } finally { rmSync(at, { recursive: true }) }
}

/** Puts the reader of words in pictures into `to`, but for a Mac. Whether it did. */
export async function letters(target: string, to: string): Promise<boolean> {
  if (target.includes('apple')) return false
  mkdirSync(to, { recursive: true })
  for (const [file, from, sum] of LETTERS) cpSync(await fetched('The reader of words in pictures', `https://huggingface.co/PaddlePaddle/${from}`, sum, `letters-${sum.slice(0, 12)}-${file}`), join(to, file))
  return true
}

if (import.meta.main) {
  const dev = join(root, '.dev'), target = thisComputer()
  await pdfium(target, join(dev, 'pdfium', target.includes('windows') ? 'bin' : 'lib'))
  // a Mac is given it too, so that it can be tested there
  await letters('any', join(dev, 'letters'))
  console.log(`${relative(root, dev)}: the PDF library and the reader of words in pictures, for the tests`)
}
