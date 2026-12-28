import { type Reader, type Work, hash, plain, reader, time } from '../service'
import { Refused, SignedOut, type Web } from '../web'
import { Changed, lenient, list } from './form'
import { type App, pass } from './microsoft'
import { type Attached, DAY, HOUR, PICTURE, attach, hand, unique } from './some'

interface Person { EmailAddress?: { Name?: string; Address?: string } | null }
interface Mail {
  Id: string; Subject?: string | null; Body?: { ContentType?: string; Content?: string } | null; From?: Person | null; Sender?: Person | null; ToRecipients?: Person[]; CcRecipients?: Person[]
  ReceivedDateTime?: string; HasAttachments?: boolean; IsDraft?: boolean; WebLink?: string; Flag?: { FlagStatus?: string } | null
  /** Of one that is no longer in the folder: its name in brackets, and why. */
  id?: string; reason?: string; '@removed'?: object
}
interface Attachment { Id: string; Name?: string | null; Size?: number; IsInline?: boolean; '@odata.type'?: string; SourceUrl?: string }
interface Folder { Id: string; DisplayName?: string; ChildFolderCount?: number; TotalItemCount?: number; UnreadItemCount?: number }
interface Moment { DateTime?: string; TimeZone?: string }
interface Meeting {
  Id: string; Subject?: string | null; Body?: { Content?: string } | null; Start?: Moment | null; End?: Moment | null; IsAllDay?: boolean; IsCancelled?: boolean; Location?: { DisplayName?: string } | null
  Attendees?: Person[]; Organizer?: Person | null; WebLink?: string; OnlineMeetingUrl?: string | null; Type?: string; LastModifiedDateTime?: string
  Recurrence?: { Pattern?: { Type?: string; Interval?: number; DaysOfWeek?: string[] }; Range?: { Type?: string; EndDate?: string } } | null
}
interface Page { value?: unknown; '@odata.nextLink'?: string; '@odata.deltaLink'?: string }

interface Cursor {
  /** Where to go on in each folder, by Outlook's own mark, and how full it was then. */
  folders: Record<string, { at: string; stamp: string; looked: number }>
  /** Folders for what was thrown away or never sent. */
  not: string[]
  /** The events there were at the last look. */
  events: string[]
}
type W = Work<Cursor>

/** Microsoft's own way for programs to read mail, from before Graph. Outlook's page has a token for it. */
const API = 'https://outlook.office.com/api/v2.0/me'
const MAIL = 'Subject,Body,From,Sender,ToRecipients,CcRecipients,ReceivedDateTime,HasAttachments,IsDraft,WebLink,Flag'
const EVENT = 'Subject,Body,Start,End,IsAllDay,IsCancelled,Location,Attendees,Organizer,WebLink,OnlineMeetingUrl,Type,Recurrence,LastModifiedDateTime'
/** Pictures inside a mail that are smaller are marks of a company, and dots that tell a sender it was read. */
const LOGO = 15_000, LARGE = 25 << 20

class Line {
  readonly #web: Web
  readonly #app: App
  #until = 0
  constructor(web: Web, app: App) { this.#web = web; this.#app = app }

  async enter(again = false): Promise<void> {
    const p = await pass(this.#web, this.#app, 'outlook.office.com', again)
    if (!p) throw new SignedOut()
    this.#until = p.until
    this.#web.sign(/^outlook\.office\.com$/, { authorization: `Bearer ${p.token}` })
  }
  /** Null: an answer that is allowed to be missing. The first reading can take longer than a token lasts. */
  async ask<T>(path: string, prefer = '', allow: number[] = []): Promise<T | null> {
    if (Date.now() > this.#until - 300_000) await this.enter(true)
    const get = () => this.#web.json<T | null>(API + path, { allow, headers: prefer ? { prefer } : {} })
    try { return await get() } catch (e) {
      if (!(e instanceof SignedOut)) throw e
      await this.enter(true)
      return get()
    }
  }
  async all<T extends object>(step: string, path: string, first: string): Promise<T[]> {
    const got: T[] = []
    for (let at = first; at;) {
      const a = await this.ask<Page>(path + at)
      got.push(...list<T>('Outlook', step, a?.value))
      at = after(a?.['@odata.nextLink'])
    }
    return got
  }
}
/** The next page's address may name another host of Microsoft's: only what is asked there counts. */
const after = (url: string | undefined) => URL.parse(url ?? '')?.search ?? ''

function outlook(o: { id: string; name: string; about: string; start: string; hosts: RegExp; app: App }): Reader {
  return reader<Cursor>({
    id: o.id, name: o.name, about: o.about, home: new URL(o.start).origin, colour: '#0f6cbd', version: 1, pause: 700,
    window: { start: o.start, hosts: o.hosts },
    async who(web) {
      const p = await pass(web, o.app, 'outlook.office.com')
      return p && { name: p.user || `${p.name || 'You'} on Outlook`, me: p.user }
    },

    async read(all) {
      const { w, tell } = lenient(all, 'Outlook'), l = new Line(w.web, o.app)
      await l.enter()
      const c: Cursor = w.cursor ?? { folders: {}, not: [], events: [] }
      if (!await l.ask('?$select=Id', '', [410])) throw new Error('Microsoft has closed the way in which Crowler reads Outlook. A newer version of Crowler may know another one.')

      const every = await folders(l, c)
      let bad = 0, why: Refused | undefined
      for (const [n, f] of every.entries()) {
        if (w.stopped) return 'part'
        w.progress(n, every.length)
        const k = c.folders[f.Id] ??= { at: '', stamp: '', looked: 0 }, stamp = `${f.TotalItemCount} ${f.UnreadItemCount}`
        if (!w.wanted(f.DisplayName ?? '', f.path) || (k.stamp === stamp && Date.now() - k.looked < 6 * HOUR && n > 1)) continue
        try { if (await mails(w, l, c, f, k)) Object.assign(k, { stamp, looked: Date.now() }) } catch (e) { if (!(e instanceof Refused)) throw e; bad++; why = e }
      }
      if (w.stopped) return 'part'
      if (why && bad === every.length) throw why
      if (why) w.warn(`${bad} of ${every.length} folders of your mail could not be read: ${why.message}`)
      try { await calendars(w, l, c) } catch (e) { if (!(e instanceof Refused)) throw e; w.warn('Your calendars could not be read.') }
      tell()
      if (!w.stopped) await w.keep(c)
      return 'part'
    },
  })
}

/** All folders with what they are in, the inbox and what was sent first. */
async function folders(l: Line, c: Cursor): Promise<(Folder & { path: string })[]> {
  const known = async (name: string) => (await l.ask<Folder>(`/MailFolders/${name}?$select=Id`, '', [400, 404]))?.Id ?? ''
  if (!c.not.length) for (const name of ['DeletedItems', 'JunkEmail', 'Drafts', 'Outbox']) c.not.push(await known(name))
  const got: (Folder & { path: string })[] = []
  const under = async (path: string, before: string) => {
    for (const f of await l.all<Folder>('folders', path, '?$top=100')) {
      if (!f.Id || c.not.includes(f.Id)) continue
      const name = [before, f.DisplayName].filter(Boolean).join(' / ')
      got.push({ ...f, path: name })
      if (f.ChildFolderCount) await under(`/MailFolders/${f.Id}/childfolders`, name)
    }
  }
  await under('/MailFolders', '')
  const first = [await known('Inbox'), await known('SentItems')], place = (f: Folder) => (first.indexOf(f.Id) + 3) % 3
  return got.sort((a, b) => place(a) - place(b))
}

/** What is new, changed or gone in a folder since the last time, the newest first. True when that is all. */
async function mails(w: W, l: Line, c: Cursor, f: Folder & { path: string }, k: Cursor['folders'][string]): Promise<boolean> {
  const first = `?${new URLSearchParams({ $select: MAIL, $orderby: 'ReceivedDateTime desc', ...(w.since ? { $filter: `ReceivedDateTime ge ${new Date(w.since).toISOString()}` } : {}) })}`
  while (!w.stopped) {
    const start = !k.at, a = await l.ask<Page>(`/MailFolders/${f.Id}/messages${k.at || first}`, 'odata.track-changes, odata.maxpagesize=50', [410])
    // the mark is too old: the folder is gone through again
    if (!a) { if (start) throw new Refused(410, 'Outlook'); k.at = ''; continue }
    const some = list<Mail>('Outlook', 'mail', a.value), left = some.filter(m => m.reason || m['@removed']), next = after(a['@odata.nextLink']), then = after(a['@odata.deltaLink'])
    if (!next && !then) throw new Changed('Outlook', 'where mail goes on')
    if (left.length) await gone(w, left.map(m => /\('([^']+)'\)/.exec(m.id ?? '')?.[1] ?? m.Id ?? m.id ?? ''))
    for (const m of some) if (m.Id && !m.IsDraft && !left.includes(m) && (time(m.ReceivedDateTime) ?? w.since) >= w.since) await mail(w, l, f, m)
    if (w.stopped) return false
    k.at = next || then
    await w.keep(c)
    // the first answer says nothing of what comes after it, and the last one is empty
    if (!next && !some.length && !start) return true
  }
  return false
}

const doc = (id: string) => `${hash(id)}.`
async function gone(w: W, ids: string[]): Promise<void> {
  const files = await w.known(ids.flatMap(id => Array.from({ length: 20 }, (_, n) => `file:${doc(id)}${n}`)))
  await w.gone(...ids.map(id => `mail:${id}`), ...files.keys())
}

const name = (p: Person | null | undefined) => p?.EmailAddress?.Name || p?.EmailAddress?.Address || ''
async function mail(w: W, l: Line, f: { path: string }, m: Mail): Promise<void> {
  const id = `mail:${m.Id}`, title = m.Subject?.trim() || 'No subject', html = own(m.Body?.Content ?? '', title), author = name(m.From) || name(m.Sender)
  const text = (m.Body?.ContentType === 'Text' ? html : plain(html)).slice(0, 100_000), people = unique([author, ...(m.ToRecipients ?? []).map(name), ...(m.CcRecipients ?? []).map(name)])
  const starred = m.Flag?.FlagStatus === 'Flagged', version = hash(title, text, f.path, starred, m.HasAttachments)
  // it may only have been read
  if ((await w.known([id])).get(id) === version) { await w.same(id); return }

  let all: Attachment[] = []
  if (m.HasAttachments || /\bcid:/i.test(html)) {
    const a = await l.ask<Page>(`/messages/${m.Id}/attachments?$select=Name,ContentType,Size,IsInline`, '', [403, 404])
    all = a ? list<Attachment>('Outlook', 'attachments', a.value).slice(0, 20) : []
  }
  const fit = all.flatMap((a, n): Attached[] => {
    const file = a.Name || 'attachment'
    if (/(Item|Reference)Attachment$/.test(a['@odata.type'] ?? '') || (a.Size ?? 0) > LARGE || (a.IsInline && !(PICTURE.test(file) && (a.Size ?? 0) > LOGO))) return []
    // it comes as text inside an answer
    return [{ id: `${doc(m.Id)}${n}`, name: file, url: async () => Buffer.from((await l.ask<{ ContentBytes?: string }>(`/messages/${m.Id}/attachments/${a.Id}`))?.ContentBytes ?? '', 'base64') }]
  })
  const names = all.filter(a => !a.IsInline && a.Name).map(a => a.Name!)
  const url = /^https:/.test(m.WebLink ?? '') ? m.WebLink! : ''
  await hand(w, ...attach({
    id, kind: 'mail', title, url, place: f.path, author, people, created: time(m.ReceivedDateTime), starred, version,
    parts: [{ text: [text, names.length ? `Attachments: ${names.join(', ')}` : ''].filter(Boolean).join('\n\n') }], extra: names.length ? { attachments: names } : {},
  }, fit))
}

/** What the sender wrote, without the mails it answers: those are kept by themselves. Of one sent on, everything. */
function own(html: string, title: string): string {
  if (/^\s*(fwd?|wg|tr|rv|i|enc|vs|doorst)\s*:/i.test(title)) return html
  const at = html.search(/<div[^>]*\bid="?(divRplyFwdMsg|appendonsend|mail-editor-reference-message-container)|<div[^>]*\bclass="?gmail_quote|<blockquote[^>]*\btype="?cite|<div[^>]*border-top:\s*solid #(E1E1E1|B5C4DF)/i)
  const mine = at < 0 ? html : html.slice(0, at)
  return plain(mine) ? mine : html
}

/** Events of the calendars that the user may change: not of holidays, birthdays and the like. */
async function calendars(w: W, l: Line, c: Cursor): Promise<void> {
  const now = new Set<string>()
  for (const cal of await l.all<{ Id: string; Name?: string; CanEdit?: boolean }>('calendars', '/calendars', '?$top=100')) {
    if (cal.CanEdit === false || !w.wanted(cal.Name ?? '', 'Calendar')) continue
    const path = `/calendars/${cal.Id}/events`, id = (e: Meeting) => `event:${hash(e.Id)}`
    const all = (await l.all<Meeting>('events', path, '?$select=Id,LastModifiedDateTime,End,Type&$top=500')).filter(e => e.Type === 'SeriesMaster' || !w.since || (moment(e.End, false) ?? w.since) >= w.since)
    const had = await w.known(all.map(id)), fresh = all.filter(e => had.get(id(e)) !== e.LastModifiedDateTime)
    for (const e of all) now.add(id(e))
    await w.same(...all.filter(e => !fresh.includes(e)).map(id))
    // many at once, or each by itself
    const want = new Set(fresh.map(e => e.Id))
    const full = fresh.length > 30 ? await l.all<Meeting>('events', path, `?$select=${EVENT}&$top=50`) : []
    if (fresh.length <= 30) for (const e of fresh) { const one = await l.ask<Meeting>(`/events/${e.Id}?$select=${EVENT}`, '', [404]); if (one) full.push(one) }
    await w.put(...full.filter(e => want.has(e.Id)).map(e => ({ ...event(e, cal.Name ?? 'Calendar'), id: id(e) })))
    if (w.stopped) return
  }
  await w.gone(...c.events.filter(e => !now.has(e)))
  c.events = [...now]
}

/** Times come in UTC; a whole day is the same day everywhere. */
const moment = (m: Moment | null | undefined, whole: boolean | undefined) => time(m?.DateTime && `${m.DateTime.slice(0, 19)}${!whole && (m.TimeZone ?? 'UTC') === 'UTC' ? 'Z' : ''}`)
const written = (t: number, whole: boolean | undefined) => { const d = new Date(t); return `${d.toLocaleDateString('en-GB', { weekday: 'long', day: 'numeric', month: 'long', year: 'numeric' })}${whole ? '' : `, ${d.toTimeString().slice(0, 5)}`}` }

function event(e: Meeting, calendar: string) {
  const start = moment(e.Start, e.IsAllDay), end = moment(e.End, e.IsAllDay), p = e.Recurrence?.Pattern, r = e.Recurrence?.Range, title = e.Subject?.trim() || 'No title'
  const unit = /^(Absolute|Relative)?(Dai|Week|Month|Year)/.exec(p?.Type ?? '')?.[2]?.toLowerCase().replace('dai', 'day'), by = name(e.Organizer), with_ = unique([by, ...(e.Attendees ?? []).map(name)])
  const text = [
    start === undefined ? '' : `${written(start, e.IsAllDay)}${end === undefined || end - start <= (e.IsAllDay ? DAY : 0) ? '' : ` to ${written(end - (e.IsAllDay ? DAY : 0), e.IsAllDay)}`}`,
    unit ? `Repeats every ${(p?.Interval ?? 1) > 1 ? `${p!.Interval} ${unit}s` : unit}${p?.DaysOfWeek?.length ? ` on ${p.DaysOfWeek.join(', ')}` : ''}${r?.Type === 'EndDate' && r.EndDate ? ` until ${r.EndDate}` : ''}` : '',
    e.IsCancelled ? 'Cancelled' : '', e.Location?.DisplayName ? `Where: ${e.Location.DisplayName}` : '', e.OnlineMeetingUrl ? `Link: ${e.OnlineMeetingUrl}` : '', with_.length ? `With: ${with_.join(', ')}` : '', plain(e.Body?.Content ?? '').slice(0, 20_000),
  ].filter(Boolean).join('\n')
  return { kind: 'event' as const, title, url: /^https:/.test(e.WebLink ?? '') ? e.WebLink! : '', place: calendar, author: by, people: with_, created: start, modified: time(e.LastModifiedDateTime), version: e.LastModifiedDateTime ?? hash(title, text), text }
}

/** For work and school. The page may be at any of these hosts: Microsoft is moving from the first to the last. */
export const outlookWork = outlook({
  id: 'outlook', name: 'Outlook for work', about: 'Mail with attachments, and calendars, of your work or school', start: 'https://outlook.office.com/mail/', hosts: /^outlook\.(office\.com|office365\.com|cloud\.microsoft)$/,
  app: { name: 'Outlook', pages: ['cloud.microsoft', 'office.com', 'office365.com'].map(h => `https://outlook.${h}/owa/favicon.ico`), back: '/mail/' },
})
export const outlookHome = outlook({
  id: 'outlook-personal', name: 'Outlook.com', about: 'Mail with attachments, and calendars, of a personal account: Outlook.com, Hotmail, Live', start: 'https://outlook.live.com/mail/', hosts: /^outlook\.live\.com$/,
  app: { name: 'Outlook', pages: ['https://outlook.live.com/owa/favicon.ico'], back: '/mail/' },
})
