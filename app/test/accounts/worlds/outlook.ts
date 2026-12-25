import assert from 'node:assert/strict'
import { type Answer, service } from '../kit'
import { kept, pages } from './microsoft'

type Mail = Record<string, unknown> & { Id: string; folder: string; ReceivedDateTime: string }
const who = (Name: string) => ({ EmailAddress: { Name, Address: `${Name.split(' ')[0]!.toLowerCase()}@acme.example` } })
/** A time some hours ago, as Outlook writes it. */
export const ago = (hours: number) => new Date(Date.now() - hours * 3_600_000).toISOString().replace(/\.\d+Z/, 'Z')
export const mail = (Id: string, folder: string, hours: number, Subject: string, html: string, more: object = {}): Mail => ({ Id, folder, Subject, Body: { ContentType: 'HTML', Content: `<html><body>${html}</body></html>` }, From: who('Ana Li'), ToRecipients: [who('Me Myself')], CcRecipients: [], ReceivedDateTime: ago(hours), HasAttachments: false, IsDraft: false, WebLink: `https://outlook.office365.com/owa/?ItemID=${Id}`, Flag: { FlagStatus: 'NotFlagged' }, ...more })

/** A made-up mailbox: it keeps what changed in each folder, as the real one does. */
export function box() {
  const world = {
    folders: [['F-old', 'Old things', ''], ['F-in', 'Inbox', ''], ['F-sent', 'Sent Items', ''], ['F-bin', 'Deleted Items', ''], ['F-junk', 'Junk', ''], ['F-draft', 'Drafts', ''], ['F-out', 'Outbox', ''], ['F-boats', 'Boats', 'F-in']] as [string, string, string][],
    /** In the order in which they changed. */
    log: [] as { n: number; folder: string; id: string; mail?: Mail }[],
    attached: { M1: [{ '@odata.type': '#Microsoft.OutlookServices.FileAttachment', Id: 'A1', Name: 'plan.pdf', Size: 900, IsInline: false }, { '@odata.type': '#Microsoft.OutlookServices.FileAttachment', Id: 'A2', Name: 'image001.png', Size: 90_000, IsInline: true }, { '@odata.type': '#Microsoft.OutlookServices.FileAttachment', Id: 'A3', Name: 'logo.png', Size: 4000, IsInline: true }, { '@odata.type': '#Microsoft.OutlookServices.ReferenceAttachment', Id: 'A4', Name: 'Budget.xlsx', Size: 0, IsInline: false }] } as Record<string, object[]>,
    calendars: [{ Id: 'C1', Name: 'Calendar', CanEdit: true }, { Id: 'C2', Name: 'Holidays', CanEdit: false }],
    events: [
      { Id: 'E1', Subject: 'Boat check', Start: { DateTime: '2026-03-02T09:00:00.0000000', TimeZone: 'UTC' }, End: { DateTime: '2026-03-02T10:00:00.0000000', TimeZone: 'UTC' }, Type: 'SeriesMaster', Recurrence: { Pattern: { Type: 'Weekly', Interval: 2, DaysOfWeek: ['Monday'] }, Range: { Type: 'EndDate', EndDate: '2026-12-31' } }, Location: { DisplayName: 'Pier 4' }, Organizer: who('Bo Kim'), Attendees: [who('Ana Li')], Body: { Content: '<p>Bring the list.</p>' }, WebLink: 'https://outlook.office365.com/owa/?itemid=E1', LastModifiedDateTime: '2026-03-01T00:00:00Z' },
      { Id: 'E2', Subject: 'Harbour day', IsAllDay: true, Start: { DateTime: '2026-06-01T00:00:00.0000000', TimeZone: 'UTC' }, End: { DateTime: '2026-06-02T00:00:00.0000000', TimeZone: 'UTC' }, Type: 'SingleInstance', LastModifiedDateTime: '2026-05-01T00:00:00Z' },
    ] as (Record<string, unknown> & { Id: string })[],
    forgotten: false, closed: false,
  }
  let n = 0
  const put = (m: Mail) => { world.log = world.log.filter(x => x.id !== m.Id); world.log.push({ n: ++n, folder: m.folder, id: m.Id, mail: m }) }
  const drop = (id: string) => { const m = world.log.find(x => x.id === id)!; world.log = world.log.filter(x => x.id !== id); world.log.push({ n: ++n, folder: m.folder, id }) }
  put(mail('M4', 'F-old', 9000, 'Rope', '<p>We need rope.</p>'))
  put(mail('M3', 'F-boats', 60, 'RE: Paint', '<p>Blue, please.</p><div id="divRplyFwdMsg"><b>From:</b> Me<br>Which colour?</div>'))
  put(mail('M2', 'F-sent', 50, 'Fwd: Paint', '<p>See below.</p><div id="divRplyFwdMsg"><b>From:</b> Ana<br>Blue, please.</div>', { From: who('Me Myself'), ToRecipients: [who('Bo Kim')] }))
  put(mail('M1', 'F-in', 5, 'Plan of the pier', '<p>Here it is.</p><img src="cid:image001.png@1"><img src="https://tracker.example/seen.gif">', { HasAttachments: true, CcRecipients: [who('Bo Kim')], Flag: { FlagStatus: 'Flagged' } }))
  put(mail('M9', 'F-bin', 2, 'Thrown away', '<p>x</p>'))
  put(mail('M8', 'F-draft', 1, 'Not sent', '<p>x</p>', { IsDraft: true }))

  const p = pages({ 'outlook.cloud.microsoft': {}, 'outlook.office.com': kept('https://outlook.office.com/Mail.ReadWrite https://outlook.office.com/Calendars.ReadWrite') })
  const link = (path: string, q: Record<string, string>) => `https://outlook.office365.com${path}/?${new URLSearchParams(q)}`
  const answer: Answer = ({ url, method, headers }) => {
    assert.deepEqual([url.host, method], ['outlook.office.com', 'GET'])
    if (!/^Bearer token-/.test(headers.authorization ?? '')) return new Response('', { status: 401 })
    if (world.closed) return new Response('', { status: 410 })
    const at = url.pathname.replace('/api/v2.0/me', ''), q = url.searchParams, m = (r: RegExp) => r.exec(at)?.[1]
    if (at === '') return { Id: 'me' }
    if (at === '/MailFolders') return { value: world.folders.filter(f => !f[2]).map(([Id, DisplayName]) => ({ Id, DisplayName, ChildFolderCount: Id === 'F-in' ? 1 : 0, TotalItemCount: world.log.filter(x => x.folder === Id && x.mail).length, UnreadItemCount: 0 })) }
    if (at === '/MailFolders/F-in/childfolders') return { value: [{ Id: 'F-boats', DisplayName: 'Boats', TotalItemCount: 1, UnreadItemCount: 0 }] }
    const known = { Inbox: 'F-in', SentItems: 'F-sent', DeletedItems: 'F-bin', JunkEmail: 'F-junk', Drafts: 'F-draft', Outbox: 'F-out' }[m(/^\/MailFolders\/(\w+)$/) ?? '']
    if (known) return { Id: known }
    const folder = m(/^\/MailFolders\/([\w-]+)\/messages$/)
    if (folder) {
      const of = world.log.filter(x => x.folder === folder), size = 2
      if (q.has('$skipToken') || q.has('$deltaToken')) {
        const from = Number(q.get('$skipToken') ?? q.get('$deltaToken'))
        if (world.forgotten) { world.forgotten = false; return new Response('', { status: 410 }) }
        const some = of.filter(x => x.n > from), now = some.slice(0, size), last = String(now.at(-1)?.n ?? from)
        return { value: now.map(x => x.mail ?? { id: `Messages('${x.id}')`, reason: 'deleted' }), ...(some.length > size ? { '@odata.nextLink': link(url.pathname, { $skipToken: last }) } : { '@odata.deltaLink': link(url.pathname, { $deltaToken: last }) }) }
      }
      assert.match(headers.prefer ?? '', /odata\.track-changes/)
      const since = /ge (.*)$/.exec(q.get('$filter') ?? '')?.[1] ?? '', now = of.filter(x => x.mail && x.mail.ReceivedDateTime >= since).slice(0, 1)
      // the first answer has a mark for the end though more follows
      return { value: now.map(x => x.mail), '@odata.deltaLink': link(url.pathname, { $deltaToken: String(now[0]?.n ?? 0) }) }
    }
    const list = m(/^\/messages\/(\w+)\/attachments$/), one = m(/^\/messages\/\w+\/attachments\/(\w+)$/), event = m(/^\/events\/(\w+)$/)
    if (list) return { value: world.attached[list] ?? [] }
    if (one) return { Id: one, ContentBytes: (one === 'A1' ? Buffer.from('%PDF-1.4 made up') : Buffer.concat([Buffer.from([0x89, 0x50, 0x4e, 0x47]), Buffer.alloc(5000, 7)])).toString('base64') }
    if (at === '/calendars') return { value: world.calendars }
    if (at === '/calendars/C1/events') return { value: world.events }
    if (event) return world.events.find(e => e.Id === event)
  }
  const s = service(answer), asks = () => s.asked.map(a => a.url.pathname.replace('/api/v2.0/me', ''))
  return { ...s, world, put, drop, pages: p, window: p.window, asks }
}
