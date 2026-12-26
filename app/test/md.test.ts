import assert from 'node:assert/strict'
import { test } from 'node:test'
import { pieces } from '../src/renderer/src/lib/md.ts'

test('tables and code are cut out of a text', () => {
  const t = 'Our ships:\n\n| Ship | Metres |\n| --- | ---: |\n| Alcyone | 31 |\n| Belle \\| Poule |  |\n\nAll of them sail.\n\n```sh\nmake | fast\n\n| no | table |\n```\nThe end'
  assert.deepEqual(pieces(t), [
    { is: 'text', text: 'Our ships:' },
    { is: 'table', head: ['Ship', 'Metres'], rows: [['Alcyone', '31'], ['Belle | Poule', '']] },
    { is: 'text', text: 'All of them sail.' },
    { is: 'code', text: 'make | fast\n\n| no | table |' },
    { is: 'text', text: 'The end' },
  ])
})
test('a passage that begins or ends in the middle of one', () => {
  assert.deepEqual(pieces('| Santa Marta | 27 |\n| Sirius | 40 |'), [{ is: 'table', head: [], rows: [['Santa Marta', '27'], ['Sirius', '40']] }])
  assert.deepEqual(pieces('```\nmake fast'), [{ is: 'code', text: 'make fast' }])
  assert.deepEqual(pieces('a | b\n-- | --'), [{ is: 'text', text: 'a | b\n-- | --' }])
})
