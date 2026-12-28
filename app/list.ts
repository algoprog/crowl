// Writes crowler.json, which goes with the files of a release: from it an installed Crowler learns that there is a newer
// version, and what the file for its computer must be to be the published one.
//   node list.ts FOLDER VERSION [what changed, a text file]
import { createHash } from 'node:crypto'
import { createReadStream, readFileSync, readdirSync, statSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import config from './electron-builder.config.mjs'

export interface List { version: string; notes: string; macos: string; files: { name: string; size: number; sha256: string }[] }

export async function list(folder: string, version: string, notes = ''): Promise<List> {
  // a Mac updates itself from the .zip: the .dmg is for people
  const names = readdirSync(folder).filter(f => f.includes(`-${version}-`) && /\.(zip|exe|AppImage|deb)$/.test(f)).sort()
  if (!names.length) throw new Error(`${folder} has no file of version ${version}`)
  const files = await Promise.all(names.map(async name => {
    const at = join(folder, name), sum = createHash('sha256')
    for await (const piece of createReadStream(at)) sum.update(piece as Buffer)
    return { name, size: statSync(at).size, sha256: sum.digest('hex') }
  }))
  return { version, notes: notes.trim(), macos: config.mac!.minimumSystemVersion!, files }
}

if (import.meta.main) {
  const [folder, version, notes] = process.argv.slice(2)
  if (!folder || !version) throw new Error('node list.ts FOLDER VERSION [NOTES]')
  const l = await list(folder, version, notes && readFileSync(notes, 'utf8'))
  writeFileSync(join(folder, 'crowler.json'), `${JSON.stringify(l, null, 2)}\n`)
  for (const f of l.files) console.log(`${f.sha256}  ${f.name}`)
}
