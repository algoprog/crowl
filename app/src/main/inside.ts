import { BlockList, isIP } from 'node:net'
import type { Session } from 'electron'

/** Names that can only mean this computer, or another in the same network. */
const NAMES = /(^|\.)(localhost|local|internal|home\.arpa)$/i
/** Addresses of this computer and of networks that are not the internet. 198.18.0.0/15 is left out: some proxies answer every name with one of these. */
const AROUND = new BlockList()
for (const [at, bits] of [['0.0.0.0', 8], ['10.0.0.0', 8], ['100.64.0.0', 10], ['127.0.0.0', 8], ['169.254.0.0', 16], ['172.16.0.0', 12], ['192.168.0.0', 16]] as const) AROUND.addSubnet(at, bits)
for (const [at, bits] of [['::', 127], ['fc00::', 7], ['fe80::', 10]] as const) AROUND.addSubnet(at, bits, 'ipv6')

const hostOf = (u: URL) => u.hostname.replace(/^\[|\]$|\.$/g, '')
const near = (ip: string) => AROUND.check(ip, isIP(ip) === 6 ? 'ipv6' : 'ipv4')

/** Whether an address says itself that it leads into this computer or its network. */
export function saysInside(u: URL): boolean {
  const host = hostOf(u)
  return NAMES.test(host) || (isIP(host) > 0 && near(host))
}

/** Whether it leads there, also under a name that does not say so. What is not of the web is inside too. */
export async function inside(url: string, s: Session): Promise<boolean> {
  const u = URL.parse(url)
  if (u && /^(data|blob):$/.test(u.protocol)) return false
  if (!u || !/^(https?|wss?):$/.test(u.protocol) || saysInside(u)) return true
  if (isIP(hostOf(u))) return false
  const found = s.resolveHost(hostOf(u)).then(r => r.endpoints.map(e => e.address), () => [])
  // behind a proxy this computer may not know the names of the internet, and take long to find that out
  const all = await Promise.race([found, s.resolveProxy(url).then(p => (p === 'DIRECT' ? found : new Promise<string[]>(go => setTimeout(go, 1000, []))), () => found)])
  return all.some(near)
}
