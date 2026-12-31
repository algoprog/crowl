import { useCallback, useEffect, useState } from 'react'
import type { Offer, Private, Source, Synced } from '@shared/types'
import { api, app, arrived, config, get, post, set, trouble, wrong } from '../lib/app'
import { EVERYTHING, laidOut, pathOf } from '../lib/collections'
import { bytes, many } from '../lib/say'
import { Glyph } from '../parts/glyphs'
import { change, useCollections } from './collections'
import { Choose, Field, Group, Row, Sure, Toggle } from './fields'
import { SignIn, useKey } from './naget'
import { OFTEN } from './online'
import { SourceRow, look, useSources } from './sources'

/** Collections that the user's other computers have too, kept at Naget, which cannot read them. */
export function PrivateCollections() {
  const c = config.use(), s = useSources()?.filter(x => x.sort === 'private'), [has, signed] = useKey(), ready = has === true
  const all = useCollections() ?? [], own = all.filter(x => x.id !== EVERYTHING), [sorts, setSorts] = useState<Offer[]>([])
  const [now, setNow] = useState<Synced[]>([]), [fresh, setFresh] = useState('')
  const [of, setOf] = useState(''), [code, setCode] = useState(''), [busy, setBusy] = useState(''), [bad, setBad] = useState<{ keep?: string; add?: string }>({})
  useEffect(() => { if (ready) get<Offer[]>('/v1/automatic?all=true').then(setSorts, trouble) }, [ready, of])
  // how they stand changes when one of them was looked at
  const seen = s?.map(x => `${x.id} ${x.read_at} ${x.reading}`).join()
  useEffect(() => { if (seen) get<Synced[]>('/v1/private').then(setNow, trouble) }, [seen])
  if (!c || !s) return null
  const kept = new Set(c.naget.private.map(p => p.of))
  /** What there is to choose from, but for these. */
  const choices = (but: (id: string) => boolean) => ({
    of: [] as [string, string][],
    more: [
      ['Your collections', laidOut(own).filter(([, x]) => !but(x.id)).map(([, x]) => [x.id, pathOf(own, x.id)] as const)],
      ['By kind', sorts.filter(x => !but(x.id)).map(x => [x.id, x.name] as const)],
      ['All there is', but(EVERYTHING) ? [] : [[EVERYTHING, 'Everything'] as const]],
    ] as const,
  })
  const items = [...all, ...sorts].find(x => x.id === of)?.items ?? 0
  const run = async (which: 'keep' | 'add', body: { of?: string; code?: string }) => {
    setBusy(which)
    setBad({})
    // a key that was entered a moment ago may still be on its way
    await arrived()
    try {
      setFresh((await post<{ name: string }>('/v1/private', body)).name)
      setOf('')
      setCode('')
      look()
    } catch (e) { setBad({ [which]: wrong(e) }) } finally { setBusy('') }
  }
  const none = has === null ? 'One moment' : 'This needs an account: sign in above'
  return (
    <Group title="Private collections" hint="Collections that your other computers have, too. What is in them is encrypted on this computer before it goes to Naget, which keeps it for the others and cannot read it.">
      {has === false && <SignIn does="Keeps them for your other computers. The first GB is free" done={signed} />}
      <Row
        name="Keep one there" dim={!ready}
        hint={!ready ? none : bad.keep ? <span className="bad">{bad.keep}</span>
          : of ? `${many(items, 'item')}. Their words and details go there, encrypted. Files and pictures themselves stay here`
          : 'The first GB is free. Crowler fetches the small program of Naget’s that encrypts, once'}
      >
        <Choose label="The collection to keep at Naget" now={of} set={v => { setOf(v); setBad({}) }} off={!ready} {...choices(id => kept.has(id))} />
        <button type="button" className="btn p" disabled={!of || !!busy} onClick={() => void run('keep', { of })}>{busy === 'keep' ? 'One moment…' : 'Keep it there'}</button>
      </Row>
      <Row name="Add one of another computer" dim={!ready} hint={!ready ? none : bad.add ? <span className="bad">{bad.add}</span> : 'Copy its code there, on this page, and paste it here'}>
        <input className="txt" type="password" autoComplete="off" aria-label="The code of a private collection" placeholder="Paste its code" disabled={!ready} value={code} onChange={e => { setCode(e.target.value); setBad({}) }} onKeyDown={e => { if (e.key === 'Enter' && code.trim()) void run('add', { code }) }} />
        <button type="button" className="btn p" disabled={!code.trim() || !!busy} onClick={() => void run('add', { code })}>{busy === 'add' ? 'One moment…' : 'Add it'}</button>
      </Row>
      {s.map(x => {
        const name = x.id.slice(x.id.indexOf(':') + 1), p = c.naget.private.find(p => p.name === name)
        return p && <One key={x.id} s={x} p={p} now={now.find(n => n.name === name)} fresh={name === fresh} choices={choices(id => id !== p.of && kept.has(id))} />
      })}
      <p className="tellwhere"><Glyph of="lock" size={15} /><span>Naget sees how large a collection is and when it changes. What is in it opens only with its code, and Naget never gets that.</span></p>
    </Group>
  )
}

function One({ s, p, now, fresh, choices }: { s: Source; p: Private; now: Synced | undefined; fresh: boolean; choices: Pick<Parameters<typeof Choose>[0], 'of' | 'more'> }) {
  const put = (change: Partial<Private>) => void set({ naget: { private: (config.now?.naget.private ?? []).map(x => (x.name === p.name ? { ...x, ...change } : x)) } })
  const at = `/v1/private/${encodeURIComponent(p.name)}`, its = config.use()?.collections.find(x => x.id === p.of)
  const parts = [now && now.own > 0 && `${many(now.own, 'item')} from here`, s.items > 0 && `${many(s.items, 'item')} from your other computers`].filter(Boolean)
  return (
    <SourceRow s={s} fresh={fresh} well={now && <>{parts.join(', ') || 'Nothing in it yet'}{now.bytes > 0 && `, ${bytes(now.bytes)} at Naget`}</>}>
      <Row name="Have it on another computer" hint="Copy its code, and paste it on this page of the Crowler there. Whoever has the code and your account can read what is in it"><Code at={at} /></Row>
      <Row name="Name" hint="Naget does not hear it"><Field label="Name" now={p.title} set={title => { if (title.trim()) put({ title }) }} /></Row>
      <Row name="What this computer puts into it"><Choose label="What this computer puts into it" now={p.of} set={of => put({ of })} of={[['', 'Nothing']]} {...(choices.more && { more: choices.more })} /></Row>
      {its && <Row name="Open to AI assistants" hint="When it is off, they neither find what is in it nor hear its name"><Toggle on={its.assistants} set={assistants => change(its.id, { assistants })} label={`Open ${p.title} to AI assistants`} /></Row>}
      <Row name="How often"><Choose label="How often" now={String(p.every_minutes)} set={v => put({ every_minutes: Number(v) })} of={OFTEN} /></Row>
      <Row name="When nobody needs it any more" hint="Taken out of Crowler only here, all of it stays at Naget for your other computers. Deleted there, none of them gets it any more">
        <Sure ask="Delete it for all of them?" run={() => void api('DELETE', `${at}?everywhere=true`).then(look, trouble)}>Delete it at Naget, too</Sure>
      </Row>
    </SourceRow>
  )
}

/** Copies what opens the collection on another computer. It is never shown. */
function Code({ at }: { at: string }) {
  const [done, setDone] = useState(false)
  useEffect(() => { if (!done) return; const t = setTimeout(() => setDone(false), 2500); return () => clearTimeout(t) }, [done])
  const copy = useCallback(() => void get<{ code: string }>(`${at}/code`).then(x => app.copy(x.code)).then(() => setDone(true), trouble), [at])
  return <button type="button" className="btn p" onClick={copy}><Glyph of={done ? 'check' : 'copy'} size={14} />{done ? 'Copied' : 'Copy its code'}</button>
}
