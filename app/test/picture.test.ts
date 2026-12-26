import assert from 'node:assert/strict'
import { EventEmitter } from 'node:events'
import { test } from 'node:test'
import type { NativeImage, WebContents } from 'electron'
import { looks } from '../src/main/picture'

/** Stands for a picture: its name, or nothing in it. */
const image = (name: string) => ({ name, isEmpty: () => !name }) as unknown as NativeImage
const nameOf = (i: NativeImage | null) => (i as unknown as { name: string } | null)?.name ?? null

/** A page that hands over what `ask` gives when it is asked for a picture, and paints `next` when it is told to paint. */
class Page extends EventEmitter {
  ask: () => Promise<NativeImage>
  next: string[]
  constructor(ask: () => Promise<NativeImage>, next: string[] = []) { super(); this.ask = ask; this.next = next }
  capturePage() { return this.ask() }
  invalidate() { this.paint(this.next.shift() ?? '') }
  paint(name: string) { this.emit('paint', {}, {}, image(name)) }
}
const look = (p: Page) => looks(p as unknown as WebContents)
const never = () => new Promise<NativeImage>(() => {})

test('a page looks as it does when it is asked for its picture', async () => {
  const p = new Page(async () => image('now')), l = look(p)
  p.paint('before')
  assert.equal(nameOf(await l()), 'now')
})

test('where a picture does not come, is empty or fails, the last thing painted counts', async () => {
  for (const ask of [never, async () => image(''), async () => { throw new Error('gone') }]) {
    const p = new Page(ask), l = look(p), t = Date.now()
    p.paint('first')
    p.paint('last')
    p.paint('')
    assert.equal(nameOf(await l()), 'last')
    assert.ok(Date.now() - t < 3000)
  }
})

test('a page that has not painted yet is told to', async () => {
  assert.equal(nameOf(await look(new Page(async () => image(''), ['', '', 'at last']))()), 'at last')
})

test('a page that never paints has no picture', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  let got: NativeImage | null | undefined
  void look(new Page(never))().then(i => { got = i })
  for (let i = 0; i < 60 && got === undefined; i++) { t.mock.timers.tick(100); await new Promise(go => setImmediate(go)) }
  assert.equal(got, null)
})
