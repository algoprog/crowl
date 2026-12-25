import { useEffect, useRef, useState } from 'react'
import type { Category, Kind, Llm } from '@shared/types'
import { api, app, config, get, post, set, status, trouble, wrong } from '../lib/app'
import { KINDS, bytes, many } from '../lib/say'
import { Glyph } from '../parts/glyphs'
import { Bar, Choose, Count, Field, Group, Pick, Row, Slide, Some, Sure, Toggle } from './fields'

// ---- a key, kept in the system's own keychain

/** The settings only hold the key's name. What is typed here is never shown again. */
function Secret({ name, label, onSet }: { name: string; label: string; onSet?: () => void }) {
  const [has, setHas] = useState<boolean | null>(null), [v, setV] = useState(''), [edit, setEdit] = useState(false)
  useEffect(() => { setHas(null); setEdit(false); get<{ set: boolean }>(`/v1/key/${encodeURIComponent(name)}`).then(x => setHas(x.set), trouble) }, [name])
  const keep = async (key: string) => { try { await api('PUT', `/v1/key/${encodeURIComponent(name)}`, { key }); setHas(key !== ''); setV(''); setEdit(false); onSet?.() } catch (e) { trouble(e) } }
  if (has === null) return null
  if (has && !edit) return <><span className="ok"><Glyph of="key" size={14} />In your keychain</span><button type="button" className="btn quiet" onClick={() => setEdit(true)}>Replace</button><Sure ask="Remove it?" run={() => void keep('')}>Remove</Sure></>
  return <><input className="txt" type="password" autoComplete="off" aria-label={label} placeholder="Paste the key" value={v} onChange={e => setV(e.target.value)} onKeyDown={e => { if (e.key === 'Enter' && v.trim()) void keep(v) }} /><button type="button" className="btn" disabled={!v.trim()} onClick={() => void keep(v)}>Keep</button></>
}

// ---- meaning

export const LICENCE = 'https://creativecommons.org/licenses/by-nc/4.0/'
/** The state of the model that finds by meaning, with its download. */
export function ModelState({ first }: { first?: boolean }) {
  const s = status.use(), c = config.use()
  if (!s || !c) return null
  const m = s.model, d = m.download, jina = String(c.meaning.repo).startsWith('jinaai/')
  const line = d.running ? `Downloading, ${bytes(d.done)} of ${bytes(d.all)}`
    : d.error && m.missing.length ? d.error
    : m.state === 'missing' ? 'Not on this computer yet'
    : m.state === 'off' ? 'Switched off: Crowl finds by words only'
    : m.state === 'failed' || m.error ? m.error || 'It does not start'
    : m.state === 'resting' ? 'Ready, and resting: it wakes with your next search'
    : m.state === 'loading' ? 'Starting'
    : 'Ready'
  return (
    <div className="model">
      <span className={`dot ${m.state === 'ready' || m.state === 'resting' ? 'ok' : d.running || m.state === 'loading' ? 'busy' : ''}`} />
      <div>
        <b>{jina ? 'Jina Embeddings v5.1 omni nano' : String(c.meaning.model)}</b>
        <p>{line}</p>
        {d.running && <Bar part={d.done / Math.max(1, d.all)} />}
        {(m.state === 'missing' || first) && jina && <p className="lic">By Jina AI, free for uses that do not earn money (<button type="button" className="link" onClick={() => void app.openAddress(LICENCE)}>CC BY-NC 4.0</button>). For business use, ask Jina AI for a licence, or choose another model {first ? 'in the settings' : 'below'}.</p>}
      </div>
      {d.running ? <button type="button" className="btn quiet" onClick={() => void post('/v1/model', { do: 'stop' }).catch(trouble)}>Stop</button>
        : m.missing.length > 0 && c.meaning.with === 'local' ? <button type="button" className="btn p" onClick={() => void post('/v1/model', { do: 'fetch' }).catch(trouble)}>{d.error ? 'Try again' : 'Agree and download'}</button> : null}
    </div>
  )
}

const BITS = [[1, '1 bit'], [2, '2 bits'], [4, '4 bits'], [8, '8 bits']] as const
export function Meaning() {
  const c = config.use(), s = status.use()
  if (!c) return null
  const m = c.meaning as unknown as { with: string; repo: string; model: string; vision: string; model_path: string; vision_path: string; gpu: boolean; rest_minutes: number; query_prefix: string; passage_prefix: string; dims: number; bits: number; search: string; quick_from: number; api: { base_url: string; model: string; key: string; pictures: boolean }; about: Record<string, boolean> }
  const ix = c.indexing as { photo_tokens: number; page_tokens: number; passages: string; passage: number; overlap: number; page_pictures: number }
  const put = (p: Partial<typeof m>) => void set({ meaning: p } as never)
  const n = s?.passages ?? 0, dims = m.dims || 768, each = dims * m.bits / 8 + 8
  return (
    <>
      <p className="hint">This model turns words and pictures into meaning, so that “the place we rented by the sea” finds a booking that says neither. It runs on this computer, and nothing you have leaves it.</p>
      {m.with === 'local' && <ModelState />}
      <Group>
        <Row name="Find by meaning"><Pick label="Find by meaning" now={m.with} set={v => put({ with: v })} of={[['local', 'On this computer'], ['api', 'On a server'], ['off', 'Off']]} /></Row>
        {m.with === 'api' && (
          <>
            <Row name="Server" hint="One that speaks OpenAI’s embeddings, such as vLLM or Ollama"><Field label="Server" now={m.api.base_url} set={base_url => void set({ meaning: { api: { base_url } } })} kind="url" wide /></Row>
            <Row name="Model"><Field label="Model" now={m.api.model} set={model => void set({ meaning: { api: { model } } })} wide /></Row>
            <Row name="Key" hint="When the server wants one"><Secret name={m.api.key || 'meaning'} label="Key" onSet={() => { if (!m.api.key) void set({ meaning: { api: { key: 'meaning' } } }) }} /></Row>
            <Row name="It takes pictures too"><Toggle on={m.api.pictures} set={pictures => void set({ meaning: { api: { pictures } } })} label="It takes pictures too" /></Row>
          </>
        )}
      </Group>
      {m.with !== 'off' && (
        <>
          <Group title="Room it takes" hint="With 2 bits the order of results is nearly as good as with whole numbers, in a sixteenth of the room. Another choice here means learning everything again.">
            <Row name="Each number kept in"><Pick label="Bits" now={m.bits} set={bits => put({ bits })} of={BITS} /></Row>
            <Row name="Numbers for each passage" hint="Fewer is smaller and quicker, and a little less exact"><Choose label="Numbers for each passage" now={String(m.dims)} set={v => put({ dims: Number(v) })} of={[['0', 'All of them'], ['512', '512'], ['256', '256'], ['128', '128']]} /></Row>
            <Row name={n ? `Your ${many(n, 'passage')}` : 'A million passages'} hint={n ? `A million would take ${bytes(each * 1e6)}` : undefined}><b className="fig">{bytes(each * (n || 1e6))}</b></Row>
          </Group>
          <Group title="What it is told">
            <Row name="Beside the text of each item" hint="So that “the email from Anna last spring” can be found by meaning too" under={<div className="some" role="group" aria-label="Beside the text">{([['kind', 'What it is'], ['source', 'Where it is from'], ['place', 'Its folder or chat'], ['people', 'People'], ['date', 'Date'], ['category', 'Category']] as const).map(([k, name]) => <button type="button" key={k} aria-pressed={m.about[k]} onClick={() => void set({ meaning: { about: { [k]: !m.about[k] } } })}>{name}</button>)}</div>} />
            <Row name="Long documents" hint="Cut into passages, so that the right page is found"><Pick label="Long documents" now={ix.passages} set={passages => void set({ indexing: { passages } })} of={[['auto', 'By their build'], ['length', 'By length only']]} /></Row>
            <Row name="A passage has at most"><Count label="Characters of a passage" now={ix.passage} set={passage => void set({ indexing: { passage } })} min={200} max={20000} unit="characters" /></Row>
            <Row name="How closely it looks at a photo"><Pick label="Photos" now={ix.photo_tokens} set={photo_tokens => void set({ indexing: { photo_tokens } })} of={[[256, 'Quickly'], [384, 'Normal'], [768, 'Closely']]} /></Row>
            <Row name="How closely it looks at a page"><Pick label="Pages" now={ix.page_tokens} set={page_tokens => void set({ indexing: { page_tokens } })} of={[[512, 'Quickly'], [1024, 'Normal'], [2048, 'Closely']]} /></Row>
          </Group>
          {m.with === 'local' && (
            <Group title="How it runs">
              <Row name="Use the graphics chip" hint="Much quicker, and the rest of the computer stays free"><Toggle on={m.gpu} set={gpu => put({ gpu })} label="Use the graphics chip" /></Row>
              <Row name="Give its memory back" hint="After so long without a search or anything new"><Choose label="Give its memory back" now={String(m.rest_minutes)} set={v => put({ rest_minutes: Number(v) })} of={[['5', 'After 5 minutes'], ['20', 'After 20 minutes'], ['60', 'After an hour'], ['0', 'Never']]} /></Row>
            </Group>
          )}
          <details className="fold">
            <summary>Another model</summary>
            <Group hint="Any embedding model in GGUF form that llama.cpp can run, from Hugging Face or from this computer. Pictures need a model with a picture part (mmproj).">
              <Row name="On Hugging Face"><Field label="Repository" now={m.repo} set={repo => put({ repo })} wide mono /></Row>
              <Row name="Model file"><Field label="Model file" now={m.model} set={model => put({ model })} wide mono /></Row>
              <Row name="Picture file"><Field label="Picture file" now={m.vision} set={vision => put({ vision })} hint="None: words only" wide mono /></Row>
              <Row name="Or a file here"><Field label="Path of the model" now={m.model_path} set={model_path => put({ model_path })} hint="/path/to/model.gguf" wide mono /></Row>
              <Row name="Its picture file"><Field label="Path of the picture file" now={m.vision_path} set={vision_path => put({ vision_path })} hint="/path/to/mmproj.gguf" wide mono /></Row>
              <Row name="Before a question"><Field label="Before a question" now={m.query_prefix} set={query_prefix => put({ query_prefix })} mono /></Row>
              <Row name="Before a passage"><Field label="Before a passage" now={m.passage_prefix} set={passage_prefix => put({ passage_prefix })} mono /></Row>
            </Group>
          </details>
        </>
      )}
    </>
  )
}

// ---- answers and labels

interface Offered { id: string; name: string; vision: boolean | null; context: number | null }
const SERVICES: [Llm['service'], string, string, string, string][] = [
  ['ollama', 'Ollama', 'On this computer, free', 'http://127.0.0.1:11434/v1', ''],
  ['vllm', 'vLLM', 'On your own server', 'http://127.0.0.1:8000/v1', ''],
  ['openai', 'OpenAI', 'Online, paid', 'https://api.openai.com/v1', 'openai'],
  ['openrouter', 'OpenRouter', 'Online, many models', 'https://openrouter.ai/api/v1', 'openrouter'],
  ['other', 'Another', 'Anything that speaks OpenAI’s chat', '', 'llm'],
]
const HERE = /^https?:\/\/(localhost|127\.|\[::1\]|0\.0\.0\.0)/

export function Answers() {
  const c = config.use()
  const [all, setAll] = useState<Offered[] | null>(null), [bad, setBad] = useState(''), [tried, setTried] = useState<{ said?: string; ms?: number; bad?: string; busy?: boolean }>({}), [again, setAgain] = useState(0)
  const l = c?.llm, where = l ? `${l.service} ${l.base_url} ${l.key}` : '', looked = useRef('')
  useEffect(() => {
    if (!l?.on || !l.base_url) return
    let live = true
    // a list from the same place stays while it is asked for again
    const same = looked.current === where
    looked.current = where
    setAll(a => (same && a?.length ? a : null))
    setBad('')
    setTried({})
    post<Offered[]>('/v1/llm/models', {}).then(m => { if (live) setAll(m) }, e => { if (live) { setAll([]); setBad(wrong(e)) } })
    return () => { live = false }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [where, l?.on, again])
  if (!c || !l) return null
  const put = (p: Partial<Llm>) => void set({ llm: p })
  const choose = (id: string) => { const s = SERVICES.find(x => x[0] === id)!; void set({ llm: { on: true, service: id, base_url: s[3] || l.base_url, key: s[4], model: '', label_model: '', vision: false } }) }
  const take = (model: string) => { const m = all?.find(x => x.id === model); put({ model, ...(m?.vision === null || !m ? {} : { vision: m.vision }), ...(m?.context ? { context: Math.min(m.context, 32768) } : {}) }) }
  const here = HERE.test(l.base_url), ask = c.ask as { passages: number; pictures: number; follow_ups: boolean; instructions: string }
  const name = SERVICES.find(x => x[0] === l.service)?.[1] ?? l.service
  const models = all?.map(m => [m.id, `${m.name}${m.vision ? ', sees pictures' : ''}`] as const) ?? []
  const test = async () => {
    setTried({ busy: true })
    try { setTried(await post<{ said: string; ms: number }>('/v1/llm/try', {})) } catch (e) { setTried({ bad: wrong(e) }) }
  }
  return (
    <>
      <p className="hint">With a language model, Crowl answers questions from what it finds, and says where each answer comes from. Choose where the model runs.</p>
      <Group>
        <Row name="Answer questions"><Toggle on={l.on} set={on => put({ on })} label="Answer questions" /></Row>
        {l.on && (
          <>
            <div className="tiles services" role="radiogroup" aria-label="Where the model runs">{SERVICES.map(([id, n, about]) => <button type="button" role="radio" key={id} aria-checked={l.service === id} className={l.service === id ? 'on' : ''} onClick={() => { if (l.service !== id) choose(id) }}><span><b>{n}</b><small>{about}</small></span></button>)}</div>
            {(l.service === 'vllm' || l.service === 'other' || l.service === 'ollama') && <Row name="Address"><Field label="Address" now={l.base_url} set={base_url => put({ base_url })} kind="url" hint="http://127.0.0.1:8000/v1" wide /></Row>}
            {l.service !== 'ollama' && <Row name="Key" hint={l.service === 'vllm' || l.service === 'other' ? 'When the server wants one' : undefined}><Secret name={l.key || l.service} label="Key" onSet={() => { if (l.key) setAgain(again + 1); else put({ key: l.service }) }} /></Row>}
            <Row name="Model" hint={bad ? <span className="bad">{bad}{l.service === 'ollama' && ' Is Ollama installed and open?'}</span> : all && !all.length ? (l.service === 'ollama' ? 'Ollama has no model yet. In the terminal: ollama pull qwen3-vl:4b' : 'The server names no models: type its name') : undefined}>
              {models.length ? <Choose label="Model" now={l.model} set={take} of={models} wide /> : <Field label="Model" now={l.model} set={model => put({ model })} hint={all || !l.base_url ? 'Name of the model' : 'Looking…'} off={!all && !!l.base_url} wide />}
              {bad && <button type="button" className="btn quiet" onClick={() => setAgain(again + 1)}><Glyph of="again" size={14} />Look again</button>}
            </Row>
            <Row name="It can look at pictures" hint="Then photos and scanned pages are given to it too"><Toggle on={l.vision} set={vision => put({ vision })} label="It can look at pictures" /></Row>
            <Row name="Try it" hint={tried.bad ? <span className="bad">{tried.bad}</span> : tried.said ? <>What colour is a clear sky? It says “{tried.said.trim()}”, after {((tried.ms ?? 0) / 1000).toFixed(1)} seconds.</> : 'Asks one short question that has nothing to do with you'}><button type="button" className="btn" disabled={!l.model || !!tried.busy} onClick={() => void test()}>{tried.busy ? 'Asking…' : 'Ask'}</button></Row>
            <p className={`tellwhere ${here ? '' : 'away'}`}><Glyph of={here ? 'lock' : 'open'} size={15} />{here ? 'Your questions and what is read for them stay on this computer.' : `When you ask, your question and the passages that may answer it are sent to ${l.service === 'vllm' || l.service === 'other' ? new URL(l.base_url || 'http://-').host : name}. Searching never sends anything.`}</p>
          </>
        )}
      </Group>
      {l.on && (
        <Group title="How it answers">
          <Row name="Reads for each question"><Count label="Passages" now={ask.passages} set={passages => void set({ ask: { passages } })} min={1} max={60} unit="passages" />{l.vision && <Count label="Pictures" now={ask.pictures} set={pictures => void set({ ask: { pictures } })} max={20} unit="pictures" />}</Row>
          <Row name="Offer questions to go on with"><Toggle on={ask.follow_ups} set={follow_ups => void set({ ask: { follow_ups } })} label="Offer questions to go on with" /></Row>
          <Row name="Your wishes" hint="Told to the model with each question" under={<Field label="Your wishes" now={ask.instructions} set={instructions => void set({ ask: { instructions } })} hint="Answer in Portuguese. Keep it short." wide lines={3} />} />
          <Row name="How freely it writes"><Slide label="How freely it writes" now={l.temperature} set={temperature => put({ temperature })} min={0} max={1} step={0.1} middle={0.2} say={v => (v < 0.15 ? 'Strictly' : v < 0.45 ? 'Closely' : v < 0.75 ? 'Freely' : 'Loosely')} /></Row>
          <Row name="Reads at most, writes at most"><Count label="Reads at most" now={l.context} set={context => put({ context })} min={1024} max={1_000_000} /><Count label="Writes at most" now={l.answer} set={answer => put({ answer })} min={50} max={32000} unit="tokens" /></Row>
        </Group>
      )}
      <Labels models={models} />
    </>
  )
}

function Labels({ models }: { models: (readonly [string, string])[] }) {
  const c = config.use()
  if (!c) return null
  const l = c.labels, put = (p: Partial<typeof l>) => void set({ labels: p })
  const cats = l.categories, change = (i: number, p: Partial<Category>) => put({ categories: cats.map((x, k) => (k === i ? { ...x, ...p } : x)) })
  return (
    <>
      <Group title="Categories and keywords" hint="Every item gets a category and a few keywords. Search by them (“money from May”), and see them in the preview.">
        <Row name="Made by"><Pick label="Made by" now={l.with} set={v => put({ with: v })} of={[['meaning', 'The meaning model'], ['llm', 'The language model'], ['off', 'Nobody']]} /></Row>
        {l.with === 'llm' && !c.llm.on && <p className="bad pad">Switch on “Answer questions” above and choose a model first.</p>}
        {l.with === 'llm' && c.llm.on && models.length > 0 && <Row name="A smaller model for this" hint="It is asked once for every item"><Choose label="Model for labels" now={c.llm.label_model} set={label_model => void set({ llm: { label_model } })} of={[['', 'The same as for answers'], ...models]} wide /></Row>}
        {l.with !== 'off' && <Row name="Keywords"><Toggle on={l.keywords} set={keywords => put({ keywords })} label="Keywords" /></Row>}
        {l.with === 'llm' && <Row name="A line that sums it up"><Toggle on={l.summary} set={summary => put({ summary })} label="A line that sums it up" /></Row>}
        {l.with !== 'off' && <Row name="For" under={<Some label="Kinds that get labels" now={l.kinds as Kind[]} set={kinds => put({ kinds })} of={(['document', 'sheet', 'slides', 'image', 'mail', 'note', 'page', 'bookmark', 'message', 'code', 'session', 'event', 'task'] as const).map(k => [k, KINDS[k][1]] as const)} />} />}
      </Group>
      {l.with !== 'off' && (
        <Group title="Your categories" end={<button type="button" className="btn" onClick={() => put({ categories: [...cats, { name: '', about: '' }] })}><Glyph of="plus" size={14} />Add</button>} hint="Say in a few words what belongs in each: that is what decides.">
          {cats.map((x, i) => (
            <div className="cat" key={i}>
              <Field label="Category" now={x.name} set={name => change(i, { name })} hint="Name" />
              <Field label={`What belongs in ${x.name}`} now={x.about} set={about => change(i, { about })} hint="What belongs in it" wide />
              <button type="button" className="icbtn" aria-label={`Take out ${x.name}`} title="Take out" onClick={() => put({ categories: cats.filter((_, k) => k !== i) })}><Glyph of="close" size={14} /></button>
            </div>
          ))}
          <div className="does pad"><Sure ask="Put Crowl’s own list back?" run={() => void set({ labels: { categories: null } })}>Back to Crowl’s list</Sure></div>
        </Group>
      )}
    </>
  )
}
