// Writes crowler.json, which goes with the files of a release: from it an installed Crowler learns that there is a newer
// version, and what the file for its computer must be to be the published one. Beside it goes crowl.json, for those who
// still have Crowl.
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

/** What Crowl reads, as Crowler was called until version 0.3.0. To the system the two are different apps, so Crowl cannot put
 *  Crowler in its own place, and people have to be told. Without a file for their computer Crowl would only say that there
 *  is none yet, and they would wait for it. With one of no size it shows these notes: it takes the file for damaged without
 *  fetching anything, and looks again a day later. Of a link it shows the words alone, so the address is written out. Of
 *  what changed it has only the sentence before the points, so that the way to Crowler is not lost among them. */
export const forCrowl = (l: List): List => ({
  ...l,
  notes: `${l.notes.split(/^- /m)[0]!.trim()}\n\n**Fetch Crowler by hand, this once.** That is what Crowl is called now, and to your system it is another app. So Crowl cannot update itself, and says that the download arrived damaged. Quit Crowl, fetch Crowler from github.com/algoprog/crowler and open it. Your index, settings, keys and connections come along, and you can take Crowl off your computer.`.trim(),
  files: l.files.map(f => ({ name: f.name, size: 0, sha256: '' })),
})

if (import.meta.main) {
  const [folder, version, notes] = process.argv.slice(2)
  if (!folder || !version) throw new Error('node list.ts FOLDER VERSION [NOTES]')
  const l = await list(folder, version, notes && readFileSync(notes, 'utf8'))
  for (const [name, what] of [['crowler.json', l], ['crowl.json', forCrowl(l)]] as const) writeFileSync(join(folder, name), `${JSON.stringify(what, null, 2)}\n`)
  for (const f of l.files) console.log(`${f.sha256}  ${f.name}`)
}
