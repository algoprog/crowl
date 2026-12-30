import { useEffect, useState } from 'react'
import type { AtNaget, Pages, Source, Topic } from '@shared/types'
import { config, post, set, trouble, wrong } from '../lib/app'
import { keyOf, keys, many } from '../lib/say'
import { Glyph } from '../parts/glyphs'
import { Field, Group, Pick, Row, Toggle, Words } from './fields'
import { Account } from './naget'
import { SourceRow, look, useSources } from './sources'

const MANY = [[100, '100'], [300, '300'], [1000, '1,000']] as const
/** What was agreed to may cost a little more by the time the pages are fetched: new ones come every day. */
const LEEWAY = 1.1
const cost = (credits: number) => `about ${credits.toLocaleString(undefined, { maximumSignificantDigits: 2 })} ${credits === 1 ? 'credit' : 'credits'}`

/** Web pages about subjects of the user's choice, which are then searched without asking anybody. `signed`: when somebody
 * signed in, or out. */
export function Topics({ a, signed }: { a: AtNaget | null; signed: () => Promise<void> }) {
  const c = config.use(), s = useSources()?.filter(x => x.sort === 'topic')
  const [about, setAbout] = useState(''), [also, setAlso] = useState<string[]>([]), [pages, setPages] = useState(300)
  if (!c || !s) return null
  const ready = a?.key === true, name = about.trim()
  const buy = async (credits: number) => {
    await post('/v1/topics', { name, about: [name, ...also], pages, credits })
    setAbout('')
    setAlso([])
    look()
  }
  return (
    <Group
      title="Web pages kept here"
      hint={<>Name a subject, and Crowler fetches the best pages about it from Naget. From then on it finds them with {keys(keyOf('web'))} without asking anybody, also without the internet.</>}
    >
      {/* (it stands above already when it searches the web as well) */}
      {c.web.with !== 'naget' && <Account a={a} look={signed} />}
      <form className="add" onSubmit={e => e.preventDefault()}>
        <input className="txt wide" aria-label="A subject" placeholder={ready ? 'how tides work' : 'This needs an account: sign in above'} disabled={!ready} value={about} spellCheck={false} onChange={e => setAbout(e.target.value)} />
      </form>
      {name && ready && (
        <>
          <Row name="Look for this, too" hint="Other words for it, or parts of it. Each is a search of its own" under={<Words now={also} set={setAlso} label="Look for this, too" hint="spring tides, tide tables" />} />
          <Row name="At most"><Pick label="Most pages" of={MANY} now={pages} set={setPages} />pages</Row>
          <Buy about={[name, ...also]} pages={pages} a={a} buy={buy} />
        </>
      )}
      {s.map(x => <TopicRow key={x.id} s={x} a={a} />)}
      {s.length > 0 && <Row name="Find them with everything else" hint={c.naget.topics_everywhere ? 'They are among the results for your own things' : 'They are found when you search the web, or look in them'}><Toggle on={c.naget.topics_everywhere} set={topics_everywhere => void set({ naget: { topics_everywhere } })} label="Find them with everything else" /></Row>}
      <p className="tellwhere away"><Glyph of="open" size={15} /><span>Naget learns the subject when its pages are fetched, and nothing of what you look for in them.</span></p>
    </Group>
  )
}

function TopicRow({ s, a }: { s: Source; a: AtNaget | null }) {
  const c = config.use(), id = s.id.slice(s.id.indexOf(':') + 1), t = c?.naget.topics.find(x => x.id === id)
  if (!c || !t) return null
  const put = (p: Partial<Topic>) => void set({ naget: { topics: c.naget.topics.map(x => (x.id === id ? { ...x, ...p } : x)) } })
  const go = (body: { credits?: number }) => post(`/v1/topic/${encodeURIComponent(id)}`, body).then(look)
  return (
    <SourceRow s={s}>
      <Row name="Name"><Field label="Name" now={t.name} set={name => put({ name })} /></Row>
      <Row name="Looks for" hint="Each is a search of its own" under={<Words now={t.about} set={about => put({ about })} label="What the pages are about" hint="how tides work" />} />
      <Row name="At most"><Pick label="Most pages" of={MANY} now={t.pages} set={pages => put({ pages })} />pages</Row>
      {!s.reading && s.unfinished && <Row name="The download is not complete" hint="What came so far is paid for, and stays"><button type="button" className="btn p" onClick={() => go({}).catch(trouble)}>Go on</button></Row>}
      {!s.reading && a?.key && t.about.length > 0 && <Buy again about={t.about} pages={t.pages} a={a} buy={credits => go({ credits })} />}
    </SourceRow>
  )
}

/** What there is and what it costs, and then the user's yes. */
function Buy({ about, pages, a, buy, again }: { about: string[]; pages: number; a: AtNaget | null; buy: (credits: number) => Promise<unknown>; again?: boolean }) {
  const [offer, setOffer] = useState<Pages | null>(null), [busy, setBusy] = useState(false), [bad, setBad] = useState('')
  const wish = JSON.stringify([about, pages])
  useEffect(() => { setOffer(null); setBad('') }, [wish])
  const run = async (f: () => Promise<unknown>) => { setBusy(true); setBad(''); try { await f() } catch (e) { setBad(wrong(e)) } finally { setBusy(false) } }
  const see = () => run(async () => setOffer(await post<Pages>('/v1/topics/offer', { about, pages })))
  const yes = () => run(async () => { await buy(offer!.credits * LEEWAY); setOffer(null) })
  // (the free credits of the day do not pay for pages)
  const short = offer && a && !a.unlimited && a.granted !== undefined && a.granted < offer.credits
  return (
    <Row
      name={offer ? (offer.pages ? many(offer.pages, 'page') : 'No page') : again ? 'Fetch them again' : 'What there is'}
      hint={bad ? <span className="bad">{bad}</span>
        : !offer ? (again ? 'The pages there are now take the place of these. You see first what that costs' : 'You see how many pages there are and what they cost, before anything is fetched')
        : !offer.pages ? 'Naget has none about this. Say it in other words'
        : short ? <span className="bad">They take {cost(offer.credits)} that were added to your account, and it has {a.granted!.toLocaleString()}. The free ones of the day do not count for pages</span>
        : `They take ${cost(offer.credits)}. The free ones of the day do not count for pages`}
    >
      {offer?.pages ? (
        <>
          <button type="button" className="btn p" disabled={busy} onClick={() => void yes()}>Fetch them</button>
          <button type="button" className="btn quiet" onClick={() => setOffer(null)}>Not now</button>
        </>
      ) : <button type="button" className={`btn ${again ? '' : 'p'}`} disabled={busy} onClick={() => void see()}>{busy ? 'Looking…' : 'See what there is'}</button>}
    </Row>
  )
}
