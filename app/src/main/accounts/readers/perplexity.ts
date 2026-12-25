import { type Turn, reader, time } from '../service'
import { SignedOut } from '../web'
import { type Entry, type Kept, type Told, conversations } from './assistants'
import { Changed, lenient, list } from './form'
import { Inside, inside } from './inside'
import { PICTURE, words } from './some'

interface Listed { slug?: string; title?: string | null; query_str?: string; last_query_datetime?: string; collection?: { title?: string } | null }
interface Answer { uuid?: string; query_str?: string; entry_created_datetime?: string; attachments?: unknown[] | null; blocks?: Block[] | null; media_items?: { image?: string; name?: string; source?: string; generated_media_metadata?: object | null }[] | null }
interface Block { intended_usage?: string; markdown_block?: { answer?: string; chunks?: string[] }; web_result_block?: { web_results?: { name?: string; url?: string; is_attachment?: boolean }[] } }
interface Thread { entries?: Answer[]; has_next_page?: boolean; next_cursor?: string | null; thread_metadata?: { title?: string } }

const NAME = 'Perplexity', HOME = 'https://www.perplexity.ai', PAGE = `${HOME}/robots.txt`, AS = 'version=2.18&source=default'
/** Where Perplexity keeps files. Pictures it only found on the web are not fetched. */
const FILES = /^https:\/\/[\w.-]+\.(amazonaws\.com|perplexity\.ai|pplx\.ai)\//
/** Its times are of Greenwich, also when they do not say so. */
const when = (s: string | undefined) => time(s && !/(Z|[+-]\d\d:?\d\d)$/.test(s) ? `${s}Z` : s)
const user = (i: Inside) => i.json<{ user?: { id?: string; username?: string; email?: string } }>(`${HOME}/api/auth/session`)

export const perplexity = reader<Kept>({
  id: 'perplexity', name: NAME, about: 'Your questions to Perplexity with the answers, pictures and projects', home: HOME, colour: '#20808d', version: 1, pause: 800,
  window: { start: `${HOME}/`, hosts: /^www\.perplexity\.ai$/ },
  async who(web) {
    const u = (await user(new Inside(NAME, PAGE, web.window)))?.user
    return u?.id ? { name: u.email || u.username || NAME, me: u.id } : null
  },

  read: own => inside(own as never, NAME, PAGE, 2000, async i => {
    // to a guest, Perplexity shows an empty list
    if (!(await user(i))?.user?.id) throw new SignedOut()
    const { w, tell } = lenient(own, NAME), c: Kept = { chats: {}, looked: 0, ...w.cursor }
    await conversations<Entry>(w as never, NAME, c, {
      lists: [async function* () {
        const seen = new Set<string>()
        for (let offset = 0, n = 0; n < 1000; n++) {
          const all = list<Listed>(NAME, 'the list of conversations', await i.json(`${HOME}/rest/thread/list_ask_threads?${AS}`, { body: { limit: 50, offset, ascending: false, search_term: '' } }))
          const fresh = all.filter(x => x.slug && !seen.has(x.slug))
          if (!fresh.length) return
          for (const x of fresh) seen.add(x.slug!)
          offset += all.length
          yield fresh.map(x => ({ id: x.slug!, title: x.title || x.query_str || '', at: when(x.last_query_datetime) ?? 0, place: x.collection?.title ?? '', starred: false, url: `${HOME}/session/${encodeURIComponent(x.slug!)}` }))
        }
      }],
      async read(e) {
        const all: Answer[] = []
        let title: string | undefined
        for (let cursor: string | null | undefined = '', n = 0; cursor !== null && cursor !== undefined && n < 100; n++) {
          const a: Thread | null = await i.json(`${HOME}/rest/thread/${encodeURIComponent(e.id)}?${AS}&with_schematized_response=true&limit=100&from_first=true${cursor ? `&cursor=${encodeURIComponent(cursor)}` : ''}`, { allow: [404] })
          if (!a) return null
          all.push(...list<Answer>(NAME, 'a conversation', a.entries))
          title ??= a.thread_metadata?.title
          cursor = a.has_next_page ? a.next_cursor : null
        }
        return told(all, title)
      },
      keep: () => w.keep(c),
    })
    tell()
    return 'part' as const
  }),
})

/** Each entry is a question and its answer. */
export function told(all: Answer[], title?: string): Told {
  const turns: Turn[] = [], odd = all.filter(a => a.query_str === undefined && !Array.isArray(a.blocks)).length
  if (all.length && odd === all.length) throw new Changed(NAME, 'an answer')
  for (const a of all) {
    const at = when(a.entry_created_datetime), blocks = Array.isArray(a.blocks) ? a.blocks : []
    // the files one added are only addresses here. Their names are among the sources.
    const names = new Map(blocks.flatMap(b => b.web_result_block?.web_results ?? []).filter(r => r?.is_attachment && r.url).map(r => [path(r.url!), r.name ?? '']))
    const files = (a.attachments ?? []).filter((x): x is string => typeof x === 'string').map((url, n) => ({ url, name: names.get(path(url)) || path(url).split('/').at(-1) || 'file', key: `${a.uuid}.${n}` }))
    const other = files.filter(f => !PICTURE.test(f.name)).map(f => f.name)
    turns.push({ who: 'me', at, text: [a.query_str, other.length ? `Files: ${other.join(', ')}` : ''].filter(Boolean).join('\n'), pictures: files.filter(f => PICTURE.test(f.name) && FILES.test(f.url)).map(f => ({ name: f.key, url: f.url, words: words(f.name) })) })
    const made = (a.media_items ?? []).filter(m => m?.image && (m.source === 'generation' || m.generated_media_metadata) && FILES.test(m.image))
    turns.push({
      who: 'them', at, text: blocks.filter(b => b.intended_usage === 'ask_text').map(b => b.markdown_block?.answer ?? b.markdown_block?.chunks?.join('') ?? '').join('\n').trim(),
      pictures: made.map((m, n) => ({ name: `${a.uuid}.made${n}`, url: m.image!, words: m.name ?? '' })),
    })
  }
  return { title, turns }
}
const path = (url: string) => decodeURIComponent(URL.parse(url)?.pathname ?? '')
