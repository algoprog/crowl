/** How long nothing may have come, in milliseconds, until a page is taken for finished: one with text on it, and one
 * that still shows nothing. */
const WRITTEN = 200, EMPTY = 600
/** A page that takes longer than this to answer was at work until then. */
const BUSY = 100
/** Some pages never stop asking. */
const LONGEST = 8000

const wait = (ms: number) => new Promise<void>(go => setTimeout(go, ms))

/** What is to be known of a page that builds itself. */
export interface Building {
  /** For how long nothing has come, and nothing is awaited. */
  still(): number
  /** Something was going on until now. */
  stirred(): void
  /** Asks the page. It answers when its own code has nothing to do. */
  ask<T>(code: string): Promise<T>
}

/** Waits until a page has built itself, or for as long as makes sense. */
export async function settled(p: Building, clock = { now: Date.now, wait }): Promise<void> {
  const idle = async () => {
    const t = clock.now()
    await p.ask('1')
    if (clock.now() - t < BUSY) return true
    p.stirred()
    return false
  }
  for (const t = clock.now(); clock.now() - t < LONGEST; await clock.wait(50)) {
    if (p.still() < WRITTEN || !await idle()) continue
    if (p.still() < EMPTY && !await p.ask<boolean>('document.body?.innerText.length > 200')) continue
    // a page often builds itself in steps, and what it has just asked for is still on its way here
    await clock.wait(100)
    if (await idle() && p.still() >= WRITTEN) return
  }
}
