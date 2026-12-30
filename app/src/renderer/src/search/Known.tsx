import { type ReactNode, useState } from 'react'
import type { Detail } from '@shared/types'
import { costs, many, money, spaced, there } from '../lib/say'
import { Marked, markWords } from '../parts/bits'
import { Glyph } from '../parts/glyphs'

/** "★ 4.6 (1,283)", in few words, or with five stars. */
export function Stars({ of: { rating = 0, best = 5, ratings }, whole }: { of: { rating?: number; best?: number; ratings?: number }; whole?: boolean }) {
  // (in percent they are said, not drawn as one of five)
  const said = `${rating.toLocaleString()}${best === 5 ? '' : best === 100 ? '%' : ` of ${best}`}`
  return (
    <span className="stars" aria-label={`Rated ${rating} of ${best}${ratings ? `, ${many(ratings, 'rating')}` : ''}`}>
      {whole ? <i style={{ '--of': `${100 * rating / best}%` } as React.CSSProperties} aria-hidden="true">★★★★★</i> : <i aria-hidden="true">★</i>}<span>{said}</span>{ratings ? <em>{whole ? many(ratings, 'rating') : `(${ratings.toLocaleString(undefined, { notation: ratings < 100_000 ? 'standard' : 'compact' })})`}</em> : null}
    </span>
  )
}

/** So many rows and reviews are shown at first. */
const ROWS = 6, REVIEWS = 2, LONG = 5

/** What a page says for programs to read, for people: what it is about, how that is rated, what it costs, what is known of it
 * and what others say. `found`: something was found in it, so all of it is there to see. */
export function Known({ all, title, words, found }: { all: Detail[]; title: string; words: string[]; found: boolean }) {
  const [main, rest] = [all.find((d, n) => !n && hasMuch(d)), all.filter((d, n) => n || !hasMuch(d))]
  const mark = (s: string) => <Marked p={markWords(s, words)} />
  return (
    <div className={`known ${found ? 'here' : ''}`}>
      {main && <Main d={main} mark={mark} found={found} />}
      {rest.map((d, n) => <details key={n} open={found && !main}><summary><b>{d.type}</b>{brief(d, title)}</summary><Inner d={d} mark={mark} /></details>)}
    </div>
  )
}
// (what matters of an article is its text: who wrote it and when is folded up)
const hasMuch = (d: Detail) => Object.keys(d.facts).some(k => k !== 'is' && k !== 'by') || !!d.reviews || !!d.questions || (d.rows.length > 0 && !/^(Article|News|Post|Page|Discussion)$/.test(d.type))
/** What one that is folded up has in it. */
function brief(d: Detail, title: string): string {
  const row = (name: string) => d.rows.find(r => r.name === name)?.values[0]
  const some = d.items ? [many(d.items.length, 'entry', 'entries')] : d.questions ? [many(d.questions.length, 'question')] : d.type === 'Where it is' ? [row('Path')] : [row('By'), row('Published')]
  return [d.name !== title && d.name, ...some].filter(Boolean).join(' · ')
}

type Mark = (s: string) => ReactNode

function Main({ d, mark, found }: { d: Detail; mark: Mark; found: boolean }) {
  const g = d.facts, price = costs(g), when = g.starts && [there(g.starts), g.ends && (g.ends.length > 10 && g.ends.slice(0, 10) === g.starts.slice(0, 10) ? there(g.ends, 'clock') : there(g.ends))].filter(Boolean).join(' to ')
  const good = g.stock && /InStock|LimitedAvailability|OnlineOnly|InStoreOnly|PreOrder|PreSale/.test(g.stock)
  // what stands in large letters is not said once more below
  const rows = d.rows.filter(r => !(when && (r.name === 'Begins' || r.name === 'Ends')) && !(g.pay && r.name === 'Pay'))
  return (
    <>
      <div className="top">
        <small>{d.type}</small>
        {g.rating !== undefined && <Stars of={g} whole />}
        {(price || g.pay) && <strong>{price || g.pay}{g.was !== undefined && <s>{money(g.was, g.currency)}</s>}</strong>}
        {g.stock && <span className={good ? 'ok' : 'bad'}>{spaced(g.stock)}</span>}
        {when && <strong>{when}</strong>}
        {g.status && <span className="bad">{spaced(g.status)}</span>}
      </div>
      <Inner d={{ ...d, rows }} mark={mark} found={found} main />
    </>
  )
}

function Inner({ d, mark, found, main }: { d: Detail; mark: Mark; found?: boolean; main?: boolean }) {
  const [more, setMore] = useState(found ?? false), [all, setAll] = useState(found ?? false)
  const rows = main && !more ? d.rows.slice(0, ROWS) : d.rows, reviews = d.reviews ?? [], shown = all ? reviews : reviews.slice(0, REVIEWS)
  return (
    <>
      {d.about && <p>{mark(d.about)}</p>}
      {rows.length > 0 && (
        <dl>
          {rows.map(({ name, values }) => (
            <div key={name}>
              <dt>{name}</dt>
              <dd>{values.length > 1 && (name === 'Steps' || values.some(v => v.length > 40)) ? <List of={values} mark={mark} steps={name === 'Steps'} all={more || !main} /> : mark(values.join(', '))}</dd>
            </div>
          ))}
        </dl>
      )}
      {main && d.rows.length > ROWS && <button type="button" className="all" onClick={() => setMore(!more)}>{more ? 'Fewer details' : `All details (${d.rows.length})`}<Glyph of={more ? 'up' : 'down'} size={13} /></button>}
      {d.items && <ul className="items">{d.items.slice(0, 100).map((i, n) => <li key={n}><span>{mark(i.name)}</span>{i.note && <em>{i.note}</em>}</li>)}</ul>}
      {reviews.length > 0 && (
        <div className="reviews">
          <h5>{many(reviews.length, 'review')} on the page</h5>
          {shown.map((r, n) => (
            <blockquote key={n} className={all ? '' : 'cut'}>
              <header>{r.rating !== undefined && <Stars of={r} whole />}{r.title && <b>{mark(r.title)}</b>}</header>
              {r.text && <p>{mark(r.text)}</p>}
              <footer>{[r.by, r.at && there(r.at, 'short')].filter(Boolean).join(', ')}</footer>
            </blockquote>
          ))}
          {(reviews.length > REVIEWS || reviews.some(r => (r.text?.length ?? 0) > 260)) && <button type="button" className="all" onClick={() => setAll(!all)}>{all ? 'Fewer reviews' : reviews.length > REVIEWS ? `All ${reviews.length} reviews` : 'Whole reviews'}<Glyph of={all ? 'up' : 'down'} size={13} /></button>}
        </div>
      )}
      {d.questions?.map((q, n) => <details key={n} open={found}><summary><b>{mark(q.asked)}</b></summary>{q.answers.map((a, k) => <p key={k}>{mark(a)}</p>)}</details>)}
    </>
  )
}
/** Long values below each other; steps with their numbers. */
function List({ of, mark, steps, all }: { of: string[]; mark: Mark; steps: boolean; all: boolean }) {
  const some = all ? of : of.slice(0, LONG), rest = of.length - some.length
  const rows = some.map((v, n) => <li key={n}>{mark(v)}</li>)
  return <>{steps ? <ol>{rows}</ol> : <ul>{rows}</ul>}{rest > 0 && <em>and {rest} more</em>}</>
}
