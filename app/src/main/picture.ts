import type { NativeImage, WebContents } from 'electron'

const wait = (ms: number) => new Promise<null>(go => setTimeout(go, ms, null))

/**
 * Tells how a page out of sight looks. Asked for a picture, a busy computer may take many seconds to hand it over, or
 * hand over an empty one: then the last thing the page painted counts. To be called before the page is opened.
 */
export function looks(c: Pick<WebContents, 'on' | 'capturePage' | 'invalidate'>): () => Promise<NativeImage | null> {
  let last: NativeImage | null = null
  const good = (i: NativeImage | null) => (i && !i.isEmpty() ? i : null)
  c.on('paint', (_e, _part, image) => { last = good(image) ?? last })
  return async () => {
    const now = good(await Promise.race([c.capturePage().catch(() => null), wait(1000)]))
    for (let i = 0; !now && !last && i < 40; i++) { c.invalidate(); await wait(100) }
    return now ?? last
  }
}
