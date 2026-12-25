import { mkdir, readFile, readdir, writeFile } from 'node:fs/promises'
import { join } from 'node:path'
import { app } from 'electron'
import { type Fetch, Web } from './web'

const folder = () => join(app.getPath('userData'), 'icons')
const TYPES: [string, RegExp][] = [['svg', /^\s*(<\?xml|<svg|<!--|<!doctype svg)/i], ['png', /^\x89PNG/], ['webp', /^RIFF....WEBP/s], ['jpg', /^\xff\xd8/], ['gif', /^GIF8/], ['ico', /^\0\0\x01\0/]]
const MIME: Record<string, string> = { svg: 'image/svg+xml', png: 'image/png', webp: 'image/webp', jpg: 'image/jpeg', gif: 'image/gif', ico: 'image/x-icon' }

export interface Picture { bytes: Buffer; mime: string }
const missing = new Set<string>()

/** The icon kept under this name. */
export async function kept(name: string): Promise<Picture | null> {
  const file = (await readdir(folder()).catch(() => [])).find(f => f.replace(/\.\w+$/, '') === `at-${name}`)
  return file ? { bytes: await readFile(join(folder(), file)), mime: MIME[file.split('.').pop()!] ?? 'image/png' } : null
}

/** The icon a website shows for itself, fetched once from there and kept. Only asked for places the user has added. */
export async function iconOf(name: string, home: string, fetch: Fetch): Promise<Picture | null> {
  const had = await kept(name)
  if (had || missing.has(name)) return had
  missing.add(name)
  const web = new Web(fetch, 0, AbortSignal.timeout(40_000)), get = (url: string) => web.ask(url, { headers: { accept: '*/*' } })
  const all: { url: string; how: number }[] = []
  try {
    const page = await get(home), html = (await page.text()).slice(0, 400_000)
    for (const [tag] of html.matchAll(/<link\b[^>]*>/gi)) {
      const at = (n: string) => new RegExp(`\\b${n}\\s*=\\s*(?:"([^"]*)"|'([^']*)'|([^\\s>]+))`, 'i').exec(tag)?.slice(1).find(x => x !== undefined) ?? ''
      const rel = at('rel').toLowerCase(), href = at('href').replaceAll('&amp;', '&')
      if (!/\bicon\b|apple-touch-icon/.test(rel) || /mask-icon/.test(rel) || !href) continue
      const size = Math.max(0, ...at('sizes').split(/\s+/).map(x => parseInt(x) || 0))
      // large enough to be sharp; drawn ones are sharp at any size
      const how = /svg/.test(at('type') + href) ? 150 : /apple-touch/.test(rel) ? 180 : size > 256 ? 100 : size || 16
      all.push({ url: new URL(href, page.url || home).href, how })
    }
  } catch { /* then the usual place */ }
  all.sort((a, b) => b.how - a.how)
  for (const { url } of [...all.slice(0, 4), { url: new URL('/favicon.ico', home).href }]) {
    try {
      const bytes = Buffer.from(await (await get(url)).arrayBuffer())
      const type = TYPES.find(t => t[1].test(bytes.subarray(0, 60).toString('latin1')))?.[0]
      if (!type || bytes.length > 400_000) continue
      await mkdir(folder(), { recursive: true })
      await writeFile(join(folder(), `at-${name}.${type}`), bytes)
      return { bytes, mime: MIME[type]! }
    } catch { /* the next, then */ }
  }
  return null
}
