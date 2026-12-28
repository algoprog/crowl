import { useEffect, useState } from 'react'
import type { Update } from '@shared/types'
import changes from '../../../../../CHANGELOG.md?raw'
import { app, config, post, set, trouble, update } from '../lib/app'
import { ago, bytes } from '../lib/say'
import { Eyes } from '../parts/glyphs'
import { Bar, Group, Row, Secret, Toggle } from './fields'

const PAGE = 'https://github.com/algoprog/crowler/releases/latest'
/** GitHub's form for a key that may read one repository, which is all this needs. Which one is left to choose there. */
const KEY = 'https://github.com/settings/personal-access-tokens/new?name=Crowler+updates&description=Lets+Crowler+look+for+new+versions&target_name=algoprog&expires_in=365&contents=read'

export function About() {
  const u = update.use(), [version, setVersion] = useState('')
  useEffect(() => { app.about().then(a => { setVersion(a.version); if (a.news) void app.seen() }, trouble) }, [])
  if (!version) return null
  const [, ...part] = changes.split(/^## /m).find(p => p.startsWith(`${version} `))?.split('\n') ?? []
  return (
    <>
      <div className="tell"><Eyes size={64} /><div><h2>Crowler {version}</h2><p>Finds what is on your computer and in your accounts</p></div></div>
      {u && <Newer u={u} />}
      {part.length > 0 && <Group title={`What changed in ${version}`}><Notes of={part.join('\n')} /></Group>}
      <Group>
        <Row name="Free software" hint="Under the AGPL, version 3. Also offered with a commercial licence."><button type="button" className="btn quiet" onClick={() => void app.licences()}>Licences</button></Row>
      </Group>
    </>
  )
}

/** Whether there is a newer version, and what can be done about it. */
function Newer({ u }: { u: Update }) {
  const c = config.use()
  const ask = (what: 'look' | 'fetch' | 'stop') => void post('/v1/update', { do: what }).catch(trouble)
  const v = u.new?.version, d = u.download, o = u.outcome, look = <button type="button" className="btn quiet" onClick={() => ask('look')}>Look now</button>
  const row = () => {
    if (u.looking) return <Row name="Looking for a new version…" />
    if (d.running) return <Row name={`Getting version ${v}`} hint={d.all ? `${bytes(d.done)} of ${bytes(d.all)}` : undefined} under={<Bar part={d.all ? d.done / d.all : 0} />}><button type="button" className="btn quiet" onClick={() => ask('stop')}>Stop</button></Row>
    if (u.ready) return <Row name={`Version ${v} is ready`} hint={u.asks ? 'Your system asks for your password. Then Crowler ends, and is back in a moment.' : u.alone ? 'It goes in by itself while nobody uses Crowler. If you do it now, Crowler is back in a moment.' : 'Crowler ends, and is back in a moment.'}><button type="button" className="btn p" onClick={() => void app.renew().catch(trouble)}>{u.asks ? 'Install' : 'Restart now'}</button></Row>
    if (v && u.stuck) return <Row name={`Version ${v} is out`} hint={u.stuck}><button type="button" className="btn p" onClick={() => void app.openAddress(PAGE)}>Open its page</button></Row>
    if (v) return <Row name={`Version ${v} is out`} hint={d.error ? <span className="bad">{d.error}</span> : `${bytes(u.new!.size)} to download`}><button type="button" className="btn p" onClick={() => ask('fetch')}>{d.error || o?.error ? 'Try again' : 'Update now'}</button></Row>
    if (u.closed) return <Row name="Versions are not open to everyone yet" hint={<>With a key for GitHub that may read algoprog/crowler, Crowler can look all the same. <button type="button" className="link" onClick={() => void app.openAddress(KEY)}>Make one</button></>}><Secret name="updates" label="Key for GitHub" onSet={() => ask('look')} />{look}</Row>
    if (u.error) return <Row name="Crowler could not look for a new version" hint={<span className="bad">{u.error}</span>}>{look}</Row>
    if (!u.version) return <Row name="Crowler does not look for new versions" hint={u.stuck} />
    const since = o && !o.error && o.to === u.version ? `Updated from ${o.from} ${ago(o.at)}. ` : ''
    return <Row name={u.looked_at ? 'This is the newest version' : 'New versions'} hint={`${since}${u.looked_at ? `Looked ${ago(u.looked_at)}.` : 'Crowler has not looked yet.'} ${u.stuck}`}>{look}</Row>
  }
  return (
    <Group title="New versions">
      {o?.error && o.to !== u.version && <p className="bad pad">{o.error}</p>}
      {row()}
      {u.new?.notes && <Notes of={u.new.notes} />}
      <Row name="Update by itself" hint={`Crowler asks github.com every few hours, which tells it nothing about you, and ${u.asks ? 'fetches a new version. Your system asks for your password before it is installed.' : 'puts a new version in place while nobody uses it.'}`}><Toggle on={c?.updates.automatic === true} set={automatic => void set({ updates: { automatic } })} label="Update by itself" /></Row>
    </Group>
  )
}

/** Bold words as such, and of links their words. */
const marked = (s: string) => s.replace(/\[([^\]]+)\]\([^)]+\)/g, '$1').split('**').map((t, i) => (i % 2 ? <b key={i}>{t}</b> : t))
/** What the change log says of a version, up to the end of its list: the rest is for those who fetch it by hand. */
function Notes({ of }: { of: string }) {
  const lines = of.split('\n'), last = lines.findLastIndex(l => l.startsWith('- '))
  return <div className="notes">{lines.slice(0, last < 0 ? undefined : last + 1).filter(l => l.trim()).map((l, i) => (l.startsWith('- ') ? <p key={i} className="point">{marked(l.slice(2))}</p> : <p key={i}>{marked(l)}</p>))}</div>
}
