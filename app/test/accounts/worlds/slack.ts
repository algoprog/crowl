import assert from 'node:assert/strict'
import type { Window } from '../../../src/main/accounts/web'
import { type Answer, picture, service } from '../kit'

export const NOW = Math.floor(Date.now() / 1000)
/** A time some minutes ago, as Slack writes it. */
export const ago = (minutes: number) => `${NOW - minutes * 60}.000100`
type Said = Record<string, unknown> & { ts: string }

/** A made-up workspace with a channel, a talk between two and one between three. */
export function acme() {
  const world = {
    people: { U1: 'Me Myself', U2: 'Ana Li', U3: 'Bo Kim' } as Record<string, string>,
    said: {
      C1: [
        { ts: ago(3000), user: 'U2', text: 'Who has the <https://maps.example/x|map of the harbour>?' },
        { ts: ago(2999), user: 'U1', text: 'It is with <@U3> &amp; the captain, see <#C9|charts>' },
        { ts: ago(2998), user: 'U3', subtype: 'channel_join', text: '<@U3> has joined' },
        { ts: ago(60), user: 'U3', text: 'Plan for Sunday?', thread_ts: ago(60), reply_count: 1, latest_reply: ago(50) },
        { ts: ago(30), user: 'U2', text: 'A picture', files: [{ id: 'F1', name: 'x.png', title: 'The old pier', mimetype: 'image/png', thumb_720: 'https://files.slack.com/f1.png' }, { id: 'F2', name: 'plan.pdf', title: 'Plan of the pier', mimetype: 'application/pdf', size: 90, url_private: 'https://files.slack.com/f2.pdf', permalink: 'https://acme.slack.com/files/F2', created: NOW }] },
        { ts: ago(29), username: 'weather', bot_id: 'B1', text: '', attachments: [{ title: 'Storm warning', text: 'Wind from the north', fields: [{ title: 'Force', value: '9' }] }] },
      ] as Said[],
      D1: [{ ts: ago(10), user: 'U9', text: 'Lunch?' }] as Said[],
      G1: [{ ts: ago(4000), user: 'U3', text: 'Us three.' }] as Said[],
    } as Record<string, Said[]>,
    threads: { [ago(60)]: [{ ts: ago(50), user: 'U1', text: 'At ten, by the clock tower.' }] } as Record<string, Said[]>,
    counts: true,
  }
  const answer: Answer = ({ url, json }) => {
    if (url.host === 'files.slack.com') return url.pathname.endsWith('.png') ? picture() : new Response('%PDF-1.4 made up')
    assert.equal(url.host, 'acme.slack.com')
    if (json.token !== 'xoxc-made-up') return { ok: false, error: 'invalid_auth' }
    const f = json as Record<string, string>
    switch (url.pathname.replace('/api/', '')) {
      case 'auth.test': return { ok: true }
      case 'users.list': return { ok: true, members: Object.entries(world.people).map(([id, name]) => ({ id, name: name.split(' ')[0]!.toLowerCase(), profile: { display_name: name } })) }
      case 'users.info': return { ok: true, user: { id: f.user, name: 'cy', real_name: 'Cy New' } }
      case 'users.conversations': return f.cursor ? { ok: true, channels: [{ id: 'D1', is_im: true, user: 'U9' }, { id: 'G1', is_mpim: true, name: 'mpdm-me--ana--bo-1' }] } : { ok: true, channels: [{ id: 'C1', name: 'general' }], response_metadata: { next_cursor: 'more' } }
      case 'client.counts': return world.counts ? { ok: true, channels: [{ id: 'C1', latest: world.said.C1!.at(-1)!.ts }], ims: [{ id: 'D1', latest: world.said.D1!.at(-1)!.ts }], mpims: [{ id: 'G1', latest: ago(4000) }] } : { ok: false, error: 'unknown_method' }
      case 'conversations.history': {
        const all = world.said[f.channel!]!.filter(m => Number(m.ts) >= Number(f.oldest)).reverse(), at = Number(f.cursor ?? 0), more = at + 3 < all.length
        return { ok: true, messages: all.slice(at, at + 3), has_more: more, response_metadata: { next_cursor: more ? String(at + 3) : '' } }
      }
      case 'conversations.replies': return { ok: true, messages: [world.said.C1!.find(m => m.ts === f.ts), ...world.threads[f.ts!]!] }
    }
  }
  const s = service(answer)
  const teams = { T1: { id: 'T1', name: 'Acme', url: 'https://acme.slack.com/', token: 'xoxc-made-up', user_id: 'U1' } }
  const window: Window = { cookie: async () => 'xoxd-made-up', run: async () => JSON.stringify({ teams }) as never }
  return { ...s, answer, world, window, teams, asks: () => s.asked.map(a => a.url.pathname.replace('/api/', '')).filter(p => p !== 'users.conversations' && p !== 'client.counts') }
}
