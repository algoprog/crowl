export type Piece = { is: 'text' | 'code'; text: string } | { is: 'table'; head: string[]; rows: string[][] }

const row = (l: string) => /^\s*\|.*\|\s*$/.test(l)
const rule = (l: string) => row(l) && l.includes('--') && /^[|\-: ]+$/.test(l.trim())
const cells = (l: string) => l.trim().replace(/^\|/, '').replace(/(?<!\\)\|$/, '').split(/(?<!\\)\|/).map(c => c.trim().replaceAll('\\|', '|'))

/** A text in Markdown, cut where a table or code stands in it: these are not drawn as words are. */
export function pieces(text: string): Piece[] {
  const out: Piece[] = [], lines = text.split('\n')
  let words: string[] = []
  const flush = () => { const t = words.join('\n').trim(); words = []; if (t) out.push({ is: 'text', text: t }) }
  for (let i = 0; i < lines.length; i++) {
    const l = lines[i]!, fence = /^\s*(`{3,}|~{3,})[^`]*$/.exec(l)?.[1]
    if (fence) {
      flush()
      const from = ++i
      while (i < lines.length && lines[i]!.trim() !== fence) i++
      out.push({ is: 'code', text: lines.slice(from, i).join('\n') })
    } else if (row(l)) {
      flush()
      const all: string[] = []
      while (i < lines.length && row(lines[i]!)) all.push(lines[i++]!)
      i--
      const named = all[1] !== undefined && rule(all[1])
      out.push({ is: 'table', head: named ? cells(all[0]!) : [], rows: all.slice(named ? 1 : 0).filter(r => !rule(r)).map(cells) })
    } else words.push(l)
  }
  flush()
  return out
}
