import type { Collection } from '@shared/types'
import { named } from './say'

export const EVERYTHING = 'everything'
/** Each folder can be looked in like a collection: it goes by its path where a collection goes by its id. */
export const isFolder = (id: string) => /^(~|[/\\]|[a-z]:[\\/]|https?:)/i.test(id)
/** The folder that a file is in. */
export const folderOf = (path: string) => path.replace(/[/\\][^/\\]*[/\\]?$/, '').replace(/^$/, '/').replace(/^[a-z]:$/i, '$&\\')

/** Collections from top to bottom, the parts of each right after it, with how deep each lies. */
export function laidOut<T extends Collection>(all: readonly T[]): [depth: number, c: T][] {
  const out: [number, T][] = [], left = new Set(all), above = (c: T) => (all.some(x => x.id === c.part_of) ? c.part_of : '')
  const put = (of: string, depth: number) => { for (const c of all) if (above(c) === of && left.delete(c)) { out.push([depth, c]); put(c.id, depth + 1) } }
  put('', 0)
  return out
}
/** Those above a collection, the nearest first. */
export function above(all: readonly Collection[], id: string): Collection[] {
  const out: Collection[] = []
  for (let c = all.find(x => x.id === id); (c = all.find(x => x.id === c?.part_of)) && !out.includes(c);) out.push(c)
  return out
}
/** The names on the way to it: "Taxes › 2025". */
export const pathOf = (all: readonly Collection[], id: string) => [...above(all, id).reverse(), ...all.filter(c => c.id === id)].map(c => c.name).join(' › ')
/** What a collection or a folder is called where there is little room. */
export const calledShort = (all: readonly Collection[], id: string) => (isFolder(id) ? named(id) : all.find(c => c.id === id)?.name ?? id)
