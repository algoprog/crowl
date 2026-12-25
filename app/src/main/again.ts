/** How long to wait before something that fell is started again: a moment at first, longer and longer when it goes on falling. */
export function patience(): () => number {
  let falls: number[] = []
  return () => {
    falls = [...falls.filter(t => Date.now() - t < 300_000), Date.now()]
    return Math.min(30_000, 400 * 3 ** (falls.length - 1))
  }
}
