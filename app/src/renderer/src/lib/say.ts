import type { Glance, Group, Hit, Item, Kind, Status, Why } from '@shared/types'
import { config } from './app'

export const GROUPS: Record<Group, string> = { files: 'Files', pictures: 'Pictures', messages: 'Messages', mail: 'Mail', web: 'Web', notes: 'Notes', sessions: 'AI sessions', people: 'People', apps: 'Apps' }
export const KINDS: Record<Kind, [one: string, many: string]> = {
  file: ['File', 'Files'], document: ['Document', 'Documents'], sheet: ['Spreadsheet', 'Spreadsheets'], slides: ['Presentation', 'Presentations'], code: ['Code', 'Code'],
  image: ['Picture', 'Pictures'], video: ['Video', 'Videos'], audio: ['Recording', 'Recordings'], page: ['Web page', 'Web pages'], bookmark: ['Bookmark', 'Bookmarks'],
  mail: ['Email', 'Emails'], message: ['Message', 'Messages'], note: ['Note', 'Notes'], event: ['Event', 'Events'], task: ['Task', 'Tasks'], contact: ['Contact', 'Contacts'],
  app: ['App', 'Apps'], folder: ['Folder', 'Folders'], post: ['Post', 'Posts'], session: ['AI session', 'AI sessions'],
}

const DAY = 86_400_000
const midnight = (t: number) => new Date(t).setHours(0, 0, 0, 0)
const say = (t: number, o: Intl.DateTimeFormatOptions) => new Intl.DateTimeFormat(undefined, o).format(t)

/** A date as short as it can be said: a time today, a day this week, a date this year. */
export function when(t: number, now = Date.now()): string {
  const days = Math.round((midnight(now) - midnight(t)) / DAY)
  if (days === 0) return say(t, { hour: '2-digit', minute: '2-digit' })
  if (days === 1) return 'Yesterday'
  if (days === -1) return 'Tomorrow'
  if (days > 1 && days < 7) return say(t, { weekday: 'long' })
  return new Date(t).getFullYear() === new Date(now).getFullYear() ? say(t, { day: 'numeric', month: 'short' }) : say(t, { month: 'short', year: 'numeric' })
}
export const day = (t: number) => say(t, { day: 'numeric', month: 'long', year: 'numeric' })
export const moment = (t: number) => say(t, { day: 'numeric', month: 'long', year: 'numeric', hour: '2-digit', minute: '2-digit' })
/** "3 hours ago", for what happened lately. */
export function ago(t: number, now = Date.now()): string {
  const s = (now - t) / 1000
  if (s < 60) return 'just now'
  const f = new Intl.RelativeTimeFormat(undefined, { numeric: 'auto' })
  return s < 3600 ? f.format(-Math.round(s / 60), 'minute') : s < 86_400 ? f.format(-Math.round(s / 3600), 'hour') : f.format(-Math.round(s / 86_400), 'day')
}

export const many = (n: number, one: string, more = `${one}s`) => `${n.toLocaleString()} ${n === 1 ? one : more}`
export function bytes(n: number): string {
  const u = ['bytes', 'KB', 'MB', 'GB', 'TB']
  let i = 0
  while (n >= 1000 && i < u.length - 1) { n /= 1000; i++ }
  return `${i && n < 10 ? n.toFixed(1) : Math.round(n)} ${u[i]}`
}
export function long(seconds: number): string {
  const s = Math.round(seconds), h = Math.floor(s / 3600), m = Math.floor(s / 60) % 60
  return h ? `${h}:${String(m).padStart(2, '0')}:${String(s % 60).padStart(2, '0')}` : `${m}:${String(s % 60).padStart(2, '0')}`
}

/** "€349", as money is written here. */
export function money(n: number, of?: string): string {
  if (!of) return n.toLocaleString()
  try { return new Intl.NumberFormat(undefined, { style: 'currency', currency: of, minimumFractionDigits: Number.isInteger(n) ? 0 : 2 }).format(n) } catch { return `${n.toLocaleString()} ${of}` }
}
/** "InStock" as "In stock". */
export const spaced = (s: string) => s.replace(/^Event(?=[A-Z])/, '').replace(/([a-z])([A-Z])/g, (_, a: string, b: string) => `${a} ${b.toLowerCase()}`)
/** A time that a page says, "2027-01-21T18:30:00+00:00", as the clock there shows it. */
export function there(s: string, how: 'long' | 'short' | 'clock' = 'long'): string {
  const m = /^(\d{4})-(\d\d)-(\d\d)(?:[T ](\d\d):(\d\d))?/.exec(s)
  if (!m) return s
  const t = Date.UTC(+m[1]!, +m[2]! - 1, +m[3]!, +(m[4] ?? 0), +(m[5] ?? 0)), clock = m[4] && `${m[4]}:${m[5]}` !== '00:00'
  return say(t, { timeZone: 'UTC', ...(how !== 'clock' && { day: 'numeric', month: how, year: 'numeric' }), ...(how === 'long' && { weekday: 'long' }), ...(clock && { hour: 'numeric', minute: '2-digit' }) })
}
/** What something costs: "€349", "€20 to €30", "Free". */
export const costs = (g: Partial<Glance>) => (g.price === undefined ? '' : g.price === 0 && !g.price_to ? 'Free' : g.price_to ? `${money(g.price, g.currency)} to ${money(g.price_to, g.currency)}` : money(g.price, g.currency))
/** What else is worth a word in a row of results, beside how it is rated. */
export const glance = (g: Partial<Glance>) => [
  g.status && spaced(g.status), g.starts && there(g.starts, 'short'), costs(g) || g.pay, g.stock && !/InStock|OnlineOnly|InStoreOnly/.test(g.stock) && spaced(g.stock),
  g.price === undefined && !g.starts && g.minutes && (g.minutes < 60 ? `${g.minutes} min` : `${Math.floor(g.minutes / 60)} h${g.minutes % 60 ? ` ${g.minutes % 60} min` : ''}`),
].filter(Boolean).join(' · ')
export const factsOf = (i: Item) => (typeof i.extra.facts === 'object' && i.extra.facts ? i.extra.facts as Partial<Glance> : null)

/** A text with the signs of Markdown drawn as what they stand for: dots and boxes of lists, headings, bold, links. */
export const tidy = (s: string) => s
  .replace(/^([ \t]*)[-*+] \[[xX]\] /gm, '$1☑ ').replace(/^([ \t]*)[-*+] \[ \] /gm, '$1☐ ').replace(/^([ \t]*)[-*+] (?=\S)/gm, '$1• ')
  .replace(/^#{1,6} +(.+)$/gm, '\n\n$1\n\n').replace(/^> ?/gm, '')
  .replace(/\*\*(?=\S)(.+?)(?<=\S)\*\*/g, '$1').replace(/\[([^\]\n]+)\]\((?:https?:|mailto:)[^)\s]+\)/g, '$1')
  .trim()

/** Where an item is, from the app it is in to the place there. */
export function where(i: Item, source: string): string {
  // (of what another computer has, the place begins with that one: "attic / ~/Boats")
  const place = i.place.replace(/(^| \/ )~\//, '$1').split(/[/\\]/).map(p => p.trim()).filter(Boolean).join(' › ')
  const file = i.source === 'files'
  if (file) return place || source
  return place && place.toLowerCase() !== source.toLowerCase() ? `${source} › ${i.kind === 'page' || i.kind === 'bookmark' ? i.place.replaceAll(' / ', ' › ') : place}` : source
}
export function used(i: Item): string {
  const n = i.uses + i.opens, last = Math.max(i.used ?? 0, i.opened ?? 0)
  if (!n && !last) return 'Not opened yet'
  const word = i.kind === 'page' || i.kind === 'bookmark' ? 'Visited' : 'Opened'
  const times = n <= 1 ? 'once' : n === 2 ? 'twice' : `${n.toLocaleString()} times`
  return `${word} ${times}${last ? `, last ${ago(last)}` : ''}`
}
export function about(i: Item): string {
  return [i.category || KINDS[i.kind][0], i.keywords.join(', ')].filter(Boolean).join(' · ')
}

/** Why a result is where it is. */
export function why(w: Why): string {
  switch (w.why) {
    case 'title': return 'your words are in its name'
    case 'text': return w.words.length ? `it says ${w.words.map(x => `“${x}”`).join(', ')}` : 'your words are in it'
    case 'told': return `its description says ${w.words.map(x => `“${x}”`).join(', ')}`
    case 'guess': return `read as “${w.word}”`
    case 'meaning': return 'it means something close to this'
    case 'looks': return 'it looks like this'
    case 'used': return `opened ${many(w.times, 'time')}`
    case 'new': return 'it is new'
    case 'picked': return 'you picked it before for these words'
    case 'pinned': return 'you pinned it'
    case 'starred': return 'you starred it'
    case 'fits': return `it fits “${w.what}”`
    case 'source': return 'you put this source first'
  }
}

/** How far Crowler is with fetching what it does not come with. */
export const readying = ({ model: { download: d } }: Status) => (d.all ? `Getting ready, ${Math.floor(100 * d.done / d.all)}%` : 'Getting ready')

/** What is still to be done with what has come in. Nothing when all is. */
export const toCome = ({ waiting: w }: Status) => (w.vectors > 0 ? `${many(w.vectors, 'passage')} still to learn` : w.pictures > 0 ? `${many(w.pictures, 'picture')} still to look through for words` : '')

/** The passage's place in words of the window: "page 3" of twelve. */
export const pageOf = (place: string) => { const n = /\bpage (\d+)\b/i.exec(place)?.[1]; return n ? Number(n) : null }

/** When in a film it was found: "12:34". Nothing when only its name was. */
export const timeOf = (h: Hit) => (h.item.kind === 'video' && h.why.some(w => w.why === 'looks' || w.why === 'text') && /^at ([\d:]+)$/.exec(h.place)?.[1]) || ''

const KEYS = {
  open: 'Enter', folder: 'Mod+Enter', look: 'Mod+Y', ask: 'Tab', web: 'Alt+Enter', wall: 'Mod+P', actions: 'Mod+K', pin: 'Mod+D', copy: 'Mod+Shift+C', similar: 'Mod+L', collection: 'Mod+E', where: 'Mod+G', inside: 'Mod+Shift+E', settings: 'Mod+,',
  next: 'ArrowDown', back: 'ArrowUp', tab: 'Mod+ArrowRight', untab: 'Mod+ArrowLeft', close: 'Escape',
}
export type Does = keyof typeof KEYS
export const DOES: Record<Does, string> = {
  open: 'Open', folder: 'Show in folder', look: 'Quick look', ask: 'Ask a question', web: 'Search the web', wall: 'Picture wall', actions: 'All actions', pin: 'Pin or unpin', copy: 'Copy path or link', similar: 'Find similar', collection: 'Next collection', where: 'Choose where to look', inside: 'Look in its folder', settings: 'Settings',
  next: 'Next result', back: 'Result before', tab: 'Next tab', untab: 'Tab before', close: 'Close',
}
export const KEYS_AT_FIRST: Record<Does, string> = KEYS
export const keyOf = (d: Does): string => config.now?.look.keys[d] ?? KEYS[d]

const mac = window.crowler.platform === 'darwin'
/** Keys as the user's keyboard names them. */
export function keys(k: string): string {
  const names: Record<string, string> = mac
    ? { Mod: '⌘', Cmd: '⌘', Command: '⌘', CommandOrControl: '⌘', Ctrl: '⌃', Control: '⌃', Alt: '⌥', Option: '⌥', Shift: '⇧', Enter: '↩', Tab: '⇥', Escape: 'esc', ArrowUp: '↑', ArrowDown: '↓', ArrowLeft: '←', ArrowRight: '→', Up: '↑', Down: '↓', Left: '←', Right: '→', Backspace: '⌫' }
    : { Mod: 'Ctrl', Cmd: 'Ctrl', Command: 'Ctrl', CommandOrControl: 'Ctrl', Control: 'Ctrl', Escape: 'Esc', ArrowUp: '↑', ArrowDown: '↓', ArrowLeft: '←', ArrowRight: '→', Up: '↑', Down: '↓', Left: '←', Right: '→' }
  return k.split('+').map(p => names[p] ?? (p.length === 1 ? p.toUpperCase() : p)).join(mac ? '' : '+')
}
/** Keys that were pressed, written as in the settings. */
export function pressed(e: { key: string; code: string; metaKey: boolean; ctrlKey: boolean; altKey: boolean; shiftKey: boolean }): string {
  const mod = mac ? e.metaKey : e.ctrlKey
  const key = e.key === ' ' ? 'Space' : e.altKey && /^(Key|Digit)/.test(e.code) ? e.code.slice(-1) : e.key.length === 1 ? e.key.toUpperCase() : e.key
  return [mod && 'Mod', mac && e.ctrlKey && 'Ctrl', !mac && e.metaKey && 'Super', e.altKey && 'Alt', e.shiftKey && 'Shift', key].filter(Boolean).join('+')
}
/** The same keys as the system names them, for those that work in every app. */
export const forSystem = (k: string) => k.replace(/\bMod\b/, 'CommandOrControl').replace(/\bArrow(Up|Down|Left|Right)\b/, '$1')
export const is = (e: Parameters<typeof pressed>[0], d: Does) => pressed(e).toLowerCase() === keyOf(d).toLowerCase()

/** What a folder is called. */
export const named = (folder: string) => (folder === '~' ? 'My home folder' : folder.split(/[/\\]/).filter(Boolean).at(-1) ?? folder)
/** What other computers put into a private collection is here as of a source that begins so. */
export const isPrivate = (source: string) => source.startsWith('private:')
/** The computer that a thing is on, when it is not this one and cannot be opened from here. */
export const elsewhere = (i: Item) => (i.open || !isPrivate(i.source) ? '' : typeof i.extra.computer === 'string' ? i.extra.computer : 'another computer')
export const isFile = (i: Item) => /^(\/|[a-z]:[\\/]|\\\\)/i.test(i.open)
export const total = (g: [Group, number][]) => g.reduce((n, x) => n + x[1], 0)
export const same = (a: Hit, b: Hit) => a.item.id === b.item.id
