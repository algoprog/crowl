import type { Config, Searcher } from '@shared/types'

/** Who can search the web, the usual one first: where what is looked for goes, and how many pages come back at most. */
export const SEARCHERS: Record<Searcher, { name: string; host: string; most: number }> = {
  naget: { name: 'Naget', host: 'naget.com', most: 50 },
  google: { name: 'Google', host: 'google.com', most: 10 },
  brave: { name: 'Brave', host: 'brave.com', most: 20 },
  duckduckgo: { name: 'DuckDuckGo', host: 'duckduckgo.com', most: 10 },
}
/** The one the user chose. */
export const searcher = (c: Config | null) => SEARCHERS[c?.web.with ?? 'naget'] ?? SEARCHERS.naget
