// What goes with a release for the copies that are out there.
import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { forCrowl, list } from '../list'

test('a release has a list for Crowler, and one that tells those who still have Crowl where to go', async () => {
  const at = mkdtempSync(join(tmpdir(), 'crowler-list-'))
  try {
    for (const f of ['Crowler-1.2.0-mac-arm64.dmg', 'Crowler-1.2.0-mac-arm64.zip', 'Crowler-1.2.0-win-x64.exe', 'Crowler-win-x64.exe']) writeFileSync(join(at, f), 'boat')
    const l = await list(at, '1.2.0', 'It finds more.\n\n- **Boats.** Also their names.\n'), old = forCrowl(l), sha256 = createHash('sha256').update('boat').digest('hex')
    assert.deepEqual(l.files, [{ name: 'Crowler-1.2.0-mac-arm64.zip', size: 4, sha256 }, { name: 'Crowler-1.2.0-win-x64.exe', size: 4, sha256 }])
    // Crowl speaks of a new version only when a file for its computer is named, and may get none that it could use
    assert.deepEqual([old.version, old.macos, old.files], ['1.2.0', l.macos, l.files.map(f => ({ name: f.name, size: 0, sha256: '' }))])
    // of a link it shows the words alone
    assert.match(old.notes, /^It finds more\.\n\n\*\*Fetch Crowler by hand, this once\.\*\* .* github\.com\/algoprog\/crowler and open it\. .*$/)
    assert.match(forCrowl({ ...l, notes: '' }).notes, /^\*\*Fetch Crowler by hand/)
  } finally { rmSync(at, { recursive: true, force: true }) }
})
