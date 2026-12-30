import { signIn } from './window'

/** Where one signs in. */
const PAGE = 'https://naget.com/login'
/** What the window keeps while one does. It is thrown away as soon as there is a key. */
export const AT_NAGET = 'naget-sign-in'

interface Made { name: string; key: string; code: string; said: string }
/** Asked in Naget's page as the one who signed in there: who that is, and a key of Crowler's own. */
const inPage = (called: string) => `(async () => {
  const token = localStorage.getItem('access_token')
  if (!token) return null
  const ask = async (path, body) => {
    const r = await fetch('/api' + path, { method: body ? 'POST' : 'GET', headers: { authorization: 'Bearer ' + token, ...(body && { 'content-type': 'application/json' }) }, ...(body && { body: JSON.stringify(body) }) })
    return [r.status, await r.json().catch(() => ({}))]
  }
  const [known, who] = await ask('/auth/me')
  if (known !== 200) return null
  const me = who.user ?? who, [, made] = await ask('/developer/keys', { name: ${JSON.stringify(called)} })
  return { name: me.display_name || me.username || me.email || '', key: made.key ?? '', code: made.error?.code ?? '', said: made.error?.message ?? '' }
})()`

const SYSTEM: Partial<Record<NodeJS.Platform, string>> = { darwin: 'Mac', win32: 'Windows', linux: 'Linux' }

/** Lets the user sign in to Naget. Gives a key made for Crowler, so that nothing else of the sign-in is needed; null when the window was closed. */
export async function atNaget(): Promise<{ name: string; key: string } | null> {
  // (one can tell it from the others there, and take it back)
  const called = `Crowler (${SYSTEM[process.platform] ?? process.platform}, ${new Date().toLocaleDateString('en-GB', { day: 'numeric', month: 'long', year: 'numeric' })})`
  let made: Made | null = null
  const who = await signIn({
    name: 'Naget', start: PAGE, profile: AT_NAGET, hosts: /(^|\.)naget\.com$/,
    who: async web => {
      made = await web.window.run<Made | null>(PAGE, inPage(called))
      return made && { name: made.name || 'Naget', me: '' }
    },
  })
  const m = made as Made | null
  if (!who || !m) return null
  if (m.code === 'early_access_required') throw new Error('Naget lets in by invitation for now, and this account has none yet. You can ask for one at naget.com.')
  if (!m.key) throw new Error(`Naget gave no key${m.said ? `: ${m.said}` : ''}. You can make one yourself at naget.com/developer/keys, and enter it here.`)
  return { name: m.name, key: m.key }
}
