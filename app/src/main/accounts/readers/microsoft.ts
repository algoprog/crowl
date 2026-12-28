import { SignedOut, type Web } from '../web'

/** One of Microsoft's web apps, as far as signing in goes. */
export interface App {
  name: string
  /**
   * Small pages on the app's own hosts. What the app keeps for its sign-in can be read there, and the app itself does
   * not start: it would show the user as present, and might mark things as read.
   */
  pages: string[]
  /** Where Microsoft sends a renewed sign-in, on the same host. */
  back: string
}
export interface Pass { token: string; until: number; host: string; name: string; user: string; tenant: string }

/**
 * Runs in the small page. It does what the app's own sign-in library (MSAL) does: takes the token kept there, or a new
 * one for the kept renewal token, or, when that has ended too (after a day), asks Microsoft in a hidden frame, where
 * the sign-in itself lasts longer. Nothing is written.
 */
const CODE = String.raw`async want => {
  const bytes = s => Uint8Array.from(atob(s.replace(/-/g, '+').replace(/_/g, '/')), c => c.charCodeAt(0))
  const text = b => btoa(String.fromCharCode(...new Uint8Array(b))).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '')
  const read = s => { try { return JSON.parse(s) } catch { return null } }
  const all = [], sealed = []
  for (let i = 0; i < localStorage.length; i++) {
    const key = localStorage.key(i), v = read(localStorage.getItem(key))
    if (v && typeof v === 'object') (v.id && v.nonce && v.data ? sealed : all).push([key, v])
  }

  // newer versions of the library seal what they keep, with a key in a cookie
  const cookie = /(?:^|;\s*)msal\.cache\.encryption=([^;]*)/.exec(document.cookie)
  const seal = cookie && read(decodeURIComponent(cookie[1]))
  let opened = 0
  if (seal && seal.key && sealed.length) {
    const key = await crypto.subtle.importKey('raw', bytes(seal.key), 'HKDF', false, ['deriveKey'])
    for (const [name, v] of sealed) for (const about of [...(name.match(/[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}/gi) || []), '']) {
      try {
        const own = await crypto.subtle.deriveKey({ name: 'HKDF', salt: bytes(v.nonce), hash: 'SHA-256', info: new TextEncoder().encode(about) }, key, { name: 'AES-GCM', length: 256 }, false, ['decrypt'])
        all.push([name, JSON.parse(new TextDecoder().decode(await crypto.subtle.decrypt({ name: 'AES-GCM', iv: new Uint8Array(12) }, own, bytes(v.data))))])
        opened++
        break
      } catch { /* sealed for another part of the app */ }
    }
  }

  // several people may have signed in here: the one the app shows
  const kept = all.map(x => x[1]).filter(v => v && v.homeAccountId)
  const newest = (a, b) => Number(b.expiresOn || 0) - Number(a.expiresOn || 0)
  const chosen = all.find(([k, v]) => k.endsWith('active-account-filters') && v && v.homeAccountId)
  const home = chosen ? chosen[1].homeAccountId : (kept.filter(v => v.credentialType === 'AccessToken').sort(newest)[0] || kept[0] || {}).homeAccountId
  if (!home) return { why: sealed.length && !opened ? 'sealed' : 'nobody' }
  const tenant = home.split('.')[1] || 'organizations', mine = kept.filter(v => v.homeAccountId === home)
  const who = mine.find(v => v.username) || {}
  const of = kind => mine.filter(v => v.credentialType === kind && v.secret && (!v.tokenType || v.tokenType === 'Bearer'))
  const last = of('AccessToken').filter(v => String(v.target).toLowerCase().includes(want.what) && (!v.realm || v.realm === tenant)).sort(newest)[0]
  const pass = (token, until) => ({ token, until, name: who.name || '', user: who.username || '', tenant })
  if (last && !want.again && last.expiresOn * 1000 > Date.now() + 600000) return pass(last.secret, last.expiresOn * 1000)

  const client = (last || of('RefreshToken')[0] || {}).clientId
  if (!client) return { why: 'ended' }
  const at = 'https://login.microsoftonline.com/' + tenant + '/oauth2/v2.0/'
  // the tenant of all personal accounts has names of its own for what may be asked: they come with the first token
  const personal = tenant === '9188040d-6c67-4c5b-b112-36a304b66dad'
  if (personal && !last) return { why: 'early' }
  const scope = (personal ? last.target : 'https://' + want.what + '/.default') + ' openid profile offline_access'
  const renew = async form => {
    const v = await (await fetch(at + 'token', { method: 'POST', body: new URLSearchParams({ client_id: client, scope, ...form }) })).json()
    return v.access_token ? pass(v.access_token, Date.now() + Number(v.expires_in) * 1000) : { why: v.error }
  }
  for (const r of of('RefreshToken')) {
    if (r.clientId !== client || r.expiresOn * 1000 < Date.now()) continue
    const a = await renew({ grant_type: 'refresh_token', refresh_token: r.secret })
    if (a.token) return a
  }

  const random = () => text(crypto.getRandomValues(new Uint8Array(32)))
  const proof = random(), state = random(), to = location.origin + want.back
  const ask = new URLSearchParams({
    client_id: client, scope, state, nonce: random(), response_type: 'code', response_mode: 'fragment', redirect_uri: to, prompt: 'none',
    code_challenge: text(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(proof))), code_challenge_method: 'S256', ...(who.username ? { login_hint: who.username } : {}),
  })
  // first without any code of the pages in the frame: then the app cannot start at the end of it either
  for (const may of ['allow-same-origin', 'allow-same-origin allow-scripts allow-forms']) {
    const f = document.createElement('iframe')
    f.setAttribute('sandbox', may)
    f.src = at + 'authorize?' + ask
    document.documentElement.append(f)
    let said = null
    for (const t = Date.now(); !said && Date.now() - t < 12000; await new Promise(go => setTimeout(go, 15))) {
      try { const h = new URLSearchParams(f.contentWindow.location.hash.slice(1)); if (h.get('state') === state) said = h } catch { /* still at Microsoft */ }
    }
    f.remove()
    if (!said) continue
    if (said.get('code')) return renew({ grant_type: 'authorization_code', code: said.get('code'), redirect_uri: to, code_verifier: proof })
    return { why: /_required$/.test(said.get('error')) ? 'ended' : said.get('error') }
  }
  return { why: 'silent' }
}`

/** What the app would send along to ask `what`, a host of Microsoft's. Null: nobody has signed in. */
export async function pass(web: Web, app: App, what: string, again = false): Promise<Pass | null> {
  let why = 'nobody'
  for (const page of app.pages) {
    let a: Omit<Pass, 'host'> & { why?: string }
    try {
      a = await web.window.run(page, `(${CODE})(${JSON.stringify({ what, again, back: app.back })})`)
    } catch {
      // these pages never send one on to sign in, so this says nothing about the sign-in: the computer may be offline
      throw new Error(`The page of ${app.name} could not be opened. Crowler tries again later.`)
    }
    if (a.token) return { ...a, host: new URL(page).origin }
    if (a.why !== 'nobody') why = a.why ?? 'silent'
  }
  if (why === 'nobody') return null
  if (why === 'ended' || why === 'invalid_grant') throw new SignedOut()
  // a short name of Microsoft's for what is wrong, nothing of the user
  throw new Error(`${app.name} did not let Crowler renew the sign-in (${/^\w{1,40}$/.test(why) ? why : 'no reason given'}). If this stays so, sign in again in Settings, under Accounts.`)
}
