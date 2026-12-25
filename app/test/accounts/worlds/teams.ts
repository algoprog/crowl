import assert from 'node:assert/strict'
import { type Answer, picture, service } from '../kit'
import { ME, TENANT, kept, pages } from './microsoft'

export const NOW = Date.now(), MIN = 60_000
/** A message's number: the time it was sent, some minutes ago. */
export const ago = (minutes: number) => String(NOW - minutes * MIN)
export const ANA = 'aaaaaaaa-0000-4000-8000-000000000002', BO = 'aaaaaaaa-0000-4000-8000-000000000003', CY = 'aaaaaaaa-0000-4000-8000-000000000004'
export const TWO = `19:${ME}_${ANA}@unq.gbl.spaces`, GROUP = '19:group@thread.v2', MEET = '19:meeting_abc@thread.v2', SHIP = '19:harbour@thread.tacv2', QUIET = '19:quiet@thread.tacv2'
const NAMES: Record<string, string> = { [ANA]: 'Ana Li', [BO]: 'Bo Kim', [CY]: 'Cy New' }

export interface Said { id: string; version?: string; messagetype?: string; content?: string; from?: string; imdisplayname?: string; originalarrivaltime?: string; rootMessageId?: string; conversationLink?: string; properties?: Record<string, unknown> }
/** Something somebody said, in the form Teams gives it. */
export const said = (minutes: number, who: string, content: string, more: Partial<Said> = {}): Said => ({
  id: ago(minutes), version: ago(minutes), messagetype: 'RichText/Html', content, from: `https://teams.microsoft.com/api/chatsvc/amer/v1/users/ME/contacts/8:orgid:${who}`,
  ...(NAMES[who] ? { imdisplayname: NAMES[who] } : { imdisplayname: 'Me Myself' }), originalarrivaltime: new Date(NOW - minutes * MIN).toISOString(), ...more,
})
const jwt = (v: object) => `x.${Buffer.from(JSON.stringify(v)).toString('base64url')}.x`
const image = (url: string) => `<img itemtype="http://schema.skype.com/AMSImage" src="${url}" alt="image">`

/** A made-up workplace with a talk between two, a group, a meeting and a channel. */
export function acme() {
  const world = {
    chats: {
      [TWO]: { threadType: 'chat' }, [GROUP]: { threadType: 'chat' }, [MEET]: { threadType: 'meeting', topic: 'Tide planning' }, [SHIP]: { threadType: 'topic', groupId: 'g1' }, '48:mentions': {}, '48:notes': {},
    } as Record<string, Record<string, string>>,
    said: {
      [TWO]: [
        said(3000, ANA, '<p>Who has the <b>map</b> of the harbour?</p>'),
        said(2999, ME, '<blockquote itemscope itemtype="http://schema.skype.com/Reply" itemid="1"><strong>Ana Li</strong><p>Who has the map</p></blockquote><p>Bo &amp; the captain</p>'),
        said(30, ANA, `<p>The old pier</p>${image('https://us-api.asm.skype.com/v1/objects/0-pier/views/imgo')}${image('https://strange.example/v1/objects/9/views/imgo')}`),
        said(29, ANA, '', { properties: { files: JSON.stringify([{ '@type': 'http://schema.skype.com/File', itemid: 'F1', fileName: 'plan.pdf', objectUrl: 'https://acme.sharepoint.example/plan.pdf' }]) } }),
      ],
      [GROUP]: [said(40, BO, '<p>Us three.</p>'), said(39, BO, '<addmember/>', { messagetype: 'ThreadActivity/AddMember' })],
      [MEET]: [said(20, BO, '<p>High water is at nine.</p>')],
      '48:notes': [said(15, ME, '<p>Buy rope</p>')],
      '48:mentions': [],
      [SHIP]: [
        said(5000, BO, '<p>Plan for Sunday?</p>', { properties: { subject: 'Sunday' } }),
        said(4999, ME, '<p>At ten, by the clock tower.</p>', { rootMessageId: ago(5000) }),
        said(50, 'bot', '', { from: '28:weather', imdisplayname: 'Weather', properties: { cards: JSON.stringify([{ content: { type: 'AdaptiveCard', body: [{ type: 'TextBlock', text: 'Storm warning' }, { type: 'FactSet', facts: [{ title: 'Force', value: '9' }] }] } }]) } }),
      ],
      [QUIET]: [said(9000, ANA, '<p>First post here</p>')],
    } as Record<string, Said[]>,
    teams: true, slow: 0, page: 3,
  }
  const p = pages({ 'teams.microsoft.com': {}, 'teams.cloud.microsoft': kept('https://api.spaces.skype.com/.default') })
  const token = jwt({ skypeid: `orgid:${ME}` })
  const answer: Answer = ({ url, method, headers, json, body }) => {
    if (url.host === 'us-api.asm.skype.com') { assert.equal(headers.authorization, `skype_token ${token}`); assert.ok(url.pathname.endsWith('/views/imgpsh_fullsize')); return picture() }
    assert.equal(url.host, 'teams.cloud.microsoft')
    const at = url.pathname, q = url.searchParams
    if (at === '/api/authsvc/v1.0/authz') {
      if (!/^Bearer token-(kept|refresh_token|authorization_code)$/.test(headers.authorization!)) return new Response('', { status: 401 })
      const here = 'https://teams.cloud.microsoft/api'
      return { tokens: { skypeToken: token, expiresIn: 3600 }, regionGtms: { chatServiceAfd: `${here}/chatsvc/emea`, middleTier: `${here}/mt/part/emea-02`, chatServiceAggregator: `${here}/csa/emea` } }
    }
    assert.equal(headers.authentication, `skypetoken=${token}`)
    if (world.slow) { world.slow--; return new Response('', { status: 429, headers: { 'retry-after': '0.01' } }) }
    if (at === '/api/mt/part/emea-02/beta/users/fetchShortProfile') { assert.equal(method, 'POST'); void json; return { value: (JSON.parse(body) as string[]).map(mri => ({ mri, displayName: NAMES[mri.replace('8:orgid:', '')] })) } }
    // everything else is only looked at
    assert.equal(method, 'GET')
    if (at === '/api/csa/emea/api/v3/teams/users/me') return world.teams ? { teams: [{ displayName: 'Harbour', teamSiteInformation: { groupId: 'g1' }, channels: [{ id: SHIP, displayName: 'Ships' }, { id: QUIET, displayName: 'Archive' }] }] } : new Response('', { status: 403 })
    const chats = '/api/chatsvc/emea/v1/users/ME/conversations', members = /^\/api\/chatsvc\/emea\/v1\/threads\/([^/]+)$/.exec(at)
    if (members) return { members: [ME, BO, CY].map(id => ({ id: `8:orgid:${id}` })) }
    // pages lead back to a host inside, as the real ones do
    const paged = <T>(all: T[], more: string) => { const from = Number(q.get('at') ?? 0), next = from + world.page; q.set('at', String(next)); return { [more]: all.slice(from, next), _metadata: next < all.length ? { backwardLink: `https://inside.example/v1/x?${q}` } : {} } }
    if (at === chats) {
      const all = Object.entries(world.chats).map(([id, threadProperties]) => { const m = world.said[id]!.reduce<Said | undefined>((a, b) => (a && Number(a.id) > Number(b.id) ? a : b), undefined); return { id, threadProperties, ...(m ? { lastMessage: { id: m.id, version: m.version, composetime: m.originalarrivaltime } } : {}) } })
      return paged(all.sort((a, b) => Number(b.lastMessage?.id ?? 0) - Number(a.lastMessage?.id ?? 0)), 'conversations')
    }
    const [, id = '', root] = /^([^;]+)(?:;messageid=(\d+))?$/.exec(decodeURIComponent(at.slice(chats.length + 1).replace(/\/messages$/, ''))) ?? []
    if (!world.said[id]) return new Response('', { status: 404 })
    const all = world.said[id]!.filter(m => (!root || m.id === root || m.rootMessageId === root) && Number(m.version) >= Number(q.get('startTime')))
    return paged(all.sort((a, b) => Number(b.version) - Number(a.version)), 'messages')
  }
  const s = service(answer)
  /** What was asked after the list of chats and teams. */
  const asks = () => s.asked.map(a => decodeURIComponent(a.url.pathname)).filter(x => x.endsWith('/messages')).map(x => x.split('/conversations/')[1]!.replace('/messages', ''))
  return { ...s, answer, world, pages: p, window: p.window, asks, TENANT }
}

/** Two people with personal accounts. */
export function home() {
  const p = pages({ 'teams.live.com': kept('service::auth.fl.teams.microsoft.com::MBI_SSL', { tenant: '9188040d-6c67-4c5b-b112-36a304b66dad' }) })
  const token = jwt({ skypeid: 'live:me' }), DI = '8:live:.cid.di'
  const all = [
    said(20, '', '<URIObject type="Picture.1" uri="https://api.asm.skype.com/v1/objects/0-cat"><OriginalName v="cat.jpg"/></URIObject>', { from: DI, imdisplayname: 'Di Ro', messagetype: 'RichText/UriObject' }),
    said(10, '', 'So <b>fluffy</b>', { from: '8:live:me', imdisplayname: 'Me Myself' }),
  ]
  const s = service(({ url, method, headers }) => {
    if (url.host === 'api.asm.skype.com') return new Response('', { status: 401 })
    if (url.pathname === '/api/auth/v2.0/authz/consumer') return { skypeToken: { skypetoken: token, expiresIn: 3600 }, regionGtms: { ams: 'https://api.asm.skype.com' } }
    assert.deepEqual([method, url.host, headers['ms-ic3-product'], headers.authorization], ['GET', 'teams.live.com', 'tfl', undefined])
    if (url.pathname.endsWith('/conversations')) return { conversations: [{ id: DI, lastMessage: { id: all.at(-1)!.id } }] }
    if (url.pathname === `/api/chatsvc/consumer/v1/users/ME/conversations/${encodeURIComponent(DI)}/messages`) return { messages: [...all].reverse() }
  })
  return { ...s, window: p.window, pages: p, DI }
}
