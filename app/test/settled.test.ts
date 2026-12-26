import assert from 'node:assert/strict'
import { test } from 'node:test'
import { settled } from '../src/main/settled'

type Span = [from: number, to: number]
/** Opens a made-up page on a clock of its own, and says when it was taken for finished. `text`: when it shows some. In
 * the time of `busy` it answers nobody, and in that of `awaits` something it asked for is on its way. */
async function opened(o: { text?: number; busy?: Span[]; awaits?: Span[] }): Promise<number> {
  let at = 0, last = 0
  const clock = { now: () => at, wait: async (ms: number) => { at += ms } }
  const within = (all: Span[] = []) => all.find(([a, b]) => a <= at && at < b)
  await settled({
    still: () => (within(o.awaits) ? 0 : at - Math.max(last, ...(o.awaits ?? []).map(([, b]) => b).filter(b => b <= at))),
    stirred: () => { last = at },
    async ask<T>(code: string) {
      at = within(o.busy)?.[1] ?? at
      at += 3
      return (code === '1' || at >= (o.text ?? Infinity)) as T
    },
  }, clock)
  return at
}
const soon = async (o: Parameters<typeof opened>[0], from: number, most = 400) => { const t = await opened(o); assert.ok(t >= from && t <= from + most, `${JSON.stringify(o)}: finished at ${t}`) }

test('a page with text on it is finished soon, and an empty one gets a little longer', async () => {
  await soon({ text: 0 }, 300, 100)
  await soon({}, 700, 100)
  await soon({ text: 0, awaits: [[0, 900]] }, 1200, 100)
  // it shows its text while an empty one is still waited for
  await soon({ text: 400 }, 500, 100)
})

test('a page that is at work is not finished, whenever that begins', async () => {
  // at work, it asks for more, which is only heard of a moment later
  for (let from = 0; from <= 300; from += 5) await soon({ text: 0, busy: [[from, from + 500]], awaits: [[from + 530, from + 900]] }, from + 900, 500)
  for (let from = 0; from <= 600; from += 10) await soon({ busy: [[from, from + 500]], awaits: [[from + 530, from + 900]] }, from + 900, 800)
})

test('a page that never comes to rest is taken as it is after a while', async () => {
  await soon({ text: 0, awaits: [[0, Infinity]] }, 8000)
  await soon({ text: 0, busy: Array.from({ length: 12 }, (_, i): Span => [i * 1000, i * 1000 + 990]) }, 8000, 1000)
})
