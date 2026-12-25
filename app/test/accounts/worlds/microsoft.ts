import { webcrypto } from 'node:crypto'
import type { Window } from '../../../src/main/accounts/web'

export const CLIENT = '11111111-2222-4333-8444-555555555555', TENANT = 'cccccccc-0000-4000-8000-00000000000c', ME = 'aaaaaaaa-0000-4000-8000-000000000001'
const HOME = `${ME}.${TENANT}`
const soon = (minutes: number) => String(Math.floor(Date.now() / 1000) + minutes * 60)

/** What the sign-in library of Microsoft's web apps keeps in a page, for somebody made up. */
export const kept = (what: string, o: { minutes?: number; tenant?: string; name?: string } = {}): Record<string, object> => {
  const tenant = o.tenant ?? TENANT, home = `${ME}.${tenant}`, who = { homeAccountId: home, environment: 'login.windows.net', clientId: CLIENT }
  return {
    [`msal.${CLIENT}.active-account-filters`]: { homeAccountId: home, localAccountId: ME, tenantId: tenant },
    [`${home}-login.windows.net-${tenant}`]: { homeAccountId: home, username: 'me@acme.example', name: o.name ?? 'Me Myself', realm: tenant },
    [`${home}-login.windows.net-accesstoken-${CLIENT}-${tenant}-x`]: { ...who, credentialType: 'AccessToken', realm: tenant, target: what, tokenType: 'Bearer', secret: 'token-kept', expiresOn: soon(o.minutes ?? 60) },
    [`${home}-login.windows.net-refreshtoken-${CLIENT}`]: { ...who, credentialType: 'RefreshToken', secret: 'renew-me', expiresOn: soon(600) },
    // somebody else who signed in here before
    [`other.${tenant}-login.windows.net-accesstoken-${CLIENT}`]: { ...who, homeAccountId: `other.${tenant}`, credentialType: 'AccessToken', realm: tenant, target: what, tokenType: 'Bearer', secret: 'token-of-another', expiresOn: soon(900) },
    'a-setting-of-the-page': { dark: true },
  }
}
export { HOME }

/** The pages of an app, by their hosts. It runs the reader's code, in a page that is made up. */
export function pages(at: Record<string, Record<string, object>>) {
  const o = {
    at, cookie: '', asked: [] as { url: string; form: Record<string, string> }[],
    /** The renewal token is no longer taken; and what Microsoft says in the hidden frame then. */
    renews: true, silently: 'code' as 'code' | 'login_required' | 'nothing', frames: 0,
    /** Seals what is kept, as newer versions of the library do. */
    async seal(host: string) {
      const raw = webcrypto.getRandomValues(new Uint8Array(32)), key = await webcrypto.subtle.importKey('raw', raw, 'HKDF', false, ['deriveKey'])
      const text = (b: Uint8Array) => Buffer.from(b).toString('base64url')
      o.cookie = `theme=dark; msal.cache.encryption=${encodeURIComponent(JSON.stringify({ id: 'k1', key: text(raw) }))}`
      for (const [name, v] of Object.entries(o.at[host]!)) {
        const nonce = webcrypto.getRandomValues(new Uint8Array(16))
        const own = await webcrypto.subtle.deriveKey({ name: 'HKDF', salt: nonce, hash: 'SHA-256', info: new TextEncoder().encode(name.includes(CLIENT) ? CLIENT : '') }, key, { name: 'AES-GCM', length: 256 }, false, ['encrypt'])
        o.at[host]![name] = { id: 'k1', nonce: text(nonce), data: text(new Uint8Array(await webcrypto.subtle.encrypt({ name: 'AES-GCM', iv: new Uint8Array(12) }, own, new TextEncoder().encode(JSON.stringify(v))))) }
      }
    },
  }
  const run = async (page: string, code: string) => {
    const u = new URL(page), names = Object.keys(o.at[u.host] ?? {})
    const localStorage = { length: names.length, key: (i: number) => names[i], getItem: (k: string) => JSON.stringify(o.at[u.host]![k]) }
    const fetch = async (url: string, init: { body: URLSearchParams }) => {
      const form = Object.fromEntries(init.body)
      o.asked.push({ url, form })
      if (form.grant_type === 'refresh_token' && !o.renews) return Response.json({ error: 'invalid_grant' }, { status: 400 })
      return Response.json({ access_token: `token-${form.grant_type}`, expires_in: 3600 })
    }
    const document = {
      cookie: o.cookie,
      createElement: () => ({
        contentWindow: { location: { hash: '' } }, src: '', setAttribute() {}, remove() {},
      }),
      documentElement: {
        append(f: { src: string; contentWindow: { location: { hash: string } } }) {
          o.frames++
          const q = new URL(f.src).searchParams
          if (q.get('redirect_uri') !== `${u.origin}/v2/authv2` && q.get('redirect_uri') !== `${u.origin}/mail/`) throw new Error('sent to a wrong place')
          if (o.silently !== 'nothing') f.contentWindow.location.hash = `#${new URLSearchParams({ state: q.get('state')!, ...(o.silently === 'code' ? { code: 'made-up' } : { error: o.silently }) })}`
        },
      },
    }
    return new Function('localStorage', 'document', 'location', 'fetch', `return ${code}`)(localStorage, document, { origin: u.origin }, fetch)
  }
  const window: Window = { run, cookie: async () => null }
  return Object.assign(o, { window })
}
