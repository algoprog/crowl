import { createHash } from 'node:crypto'
import { existsSync } from 'node:fs'
import { mkdir, readFile, stat, writeFile } from 'node:fs/promises'
import { homedir } from 'node:os'
import { dirname, join } from 'node:path'
import { app, nativeImage } from 'electron'
import type { Whole } from '@shared/types'
import type { Engine } from './engine'
import type { Accounts } from './accounts'
import type { Picture } from './accounts/icon'

/** Where the app of a source is, so that its results carry the icon the user knows. By name, for each system. */
const APPS: Record<string, { mac?: string[]; win?: string[]; linux?: string[] }> = {
  chrome: { mac: ['Google Chrome'], win: ['Google/Chrome/Application/chrome.exe'], linux: ['google-chrome'] },
  edge: { mac: ['Microsoft Edge'], win: ['Microsoft/Edge/Application/msedge.exe'], linux: ['microsoft-edge'] },
  brave: { mac: ['Brave Browser'], win: ['BraveSoftware/Brave-Browser/Application/brave.exe'], linux: ['brave-browser'] },
  vivaldi: { mac: ['Vivaldi'], win: ['Vivaldi/Application/vivaldi.exe'], linux: ['vivaldi'] },
  opera: { mac: ['Opera'], win: ['Programs/Opera/opera.exe'], linux: ['opera'] },
  chromium: { mac: ['Chromium'], linux: ['chromium', 'chromium-browser'] },
  arc: { mac: ['Arc'] }, dia: { mac: ['Dia'] }, comet: { mac: ['Comet'] },
  firefox: { mac: ['Firefox'], win: ['Mozilla Firefox/firefox.exe'], linux: ['firefox'] },
  zen: { mac: ['Zen', 'Zen Browser'], win: ['Zen Browser/zen.exe'], linux: ['zen-browser', 'zen'] }, librewolf: { mac: ['LibreWolf'], win: ['LibreWolf/librewolf.exe'], linux: ['librewolf'] },
  safari: { mac: ['Safari'] },
  messages: { mac: ['Messages'] },
  whatsapp: { mac: ['WhatsApp'] },
  'apple-mail': { mac: ['Mail'] }, thunderbird: { mac: ['Thunderbird'], win: ['Mozilla Thunderbird/thunderbird.exe'], linux: ['thunderbird'] }, outlook: { mac: ['Microsoft Outlook'] },
  'apple-notes': { mac: ['Notes'] }, 'apple-stickies': { mac: ['Stickies'] }, bear: { mac: ['Bear'] }, 'day-one': { mac: ['Day One'] },
  obsidian: { mac: ['Obsidian'], win: ['Obsidian/Obsidian.exe', 'Programs/obsidian/Obsidian.exe'], linux: ['obsidian'] }, logseq: { mac: ['Logseq'], win: ['Logseq/Logseq.exe'], linux: ['logseq'] }, joplin: { mac: ['Joplin'], win: ['Joplin/Joplin.exe'], linux: ['joplin'] },
  'apple-reminders': { mac: ['Reminders'] }, things: { mac: ['Things3', 'Things'] }, omnifocus: { mac: ['OmniFocus'] }, 'apple-calendar': { mac: ['Calendar'] }, 'apple-contacts': { mac: ['Contacts'] },
  'apple-photos': { mac: ['Photos'] }, 'apple-voice-memos': { mac: ['VoiceMemos', 'Voice Memos'] }, 'apple-books': { mac: ['Books'] }, 'apple-podcasts': { mac: ['Podcasts'] }, netnewswire: { mac: ['NetNewsWire'] },
  kobo: { mac: ['Kobo'], win: ['Kobo/Kobo.exe'] }, calibre: { mac: ['calibre'], win: ['Calibre2/calibre.exe'], linux: ['calibre'] }, zotero: { mac: ['Zotero'], win: ['Zotero/zotero.exe'], linux: ['zotero'] }, anki: { mac: ['Anki'], win: ['Anki/anki.exe'], linux: ['anki'] },
  'claude-code': { mac: ['Claude'] }, codex: { mac: ['Codex', 'ChatGPT'] }, hydor: { mac: ['Hydor'] }, cursor: { mac: ['Grok Build', 'Cursor'], win: ['Programs/cursor/Cursor.exe'], linux: ['cursor'] }, zed: { mac: ['Zed'], linux: ['zed'] }, windsurf: { mac: ['Windsurf'] }, goose: { mac: ['Goose'] },
  // assistants that no source is named after
  claude: { mac: ['Claude'], win: ['AnthropicClaude/claude.exe'] }, copilot: { mac: ['Visual Studio Code'], win: ['Programs/Microsoft VS Code/Code.exe', 'Microsoft VS Code/Code.exe'], linux: ['vscode', 'code', 'com.visualstudio.code'] },
  antigravity: { mac: ['Antigravity'], win: ['Programs/Antigravity/Antigravity.exe'], linux: ['antigravity'] }, devin: { mac: ['Devin', 'Windsurf'] }, 'lm-studio': { mac: ['LM Studio'], win: ['Programs/LM Studio/LM Studio.exe', 'Programs/lm-studio/LM Studio.exe'] },
  'vscode-projects': { mac: ['Visual Studio Code', 'VSCodium', 'Cursor', 'Windsurf'], win: ['Programs/Microsoft VS Code/Code.exe', 'Microsoft VS Code/Code.exe'], linux: ['vscode', 'code', 'com.visualstudio.code'] },
  'jetbrains-projects': { mac: ['IntelliJ IDEA', 'IntelliJ IDEA CE', 'PyCharm', 'PyCharm CE', 'WebStorm', 'PhpStorm', 'GoLand', 'RustRover', 'CLion', 'Rider', 'RubyMine', 'DataGrip', 'Android Studio'] },
  'shell-history': { mac: ['Terminal'], linux: ['org.gnome.Terminal', 'utilities-terminal'] },
  files: { mac: ['Finder'] },
}

const seen = new Map<string, Promise<Picture | null>>()

/** `source/<id>`: of the app a source belongs to. `item/<id>`: of a file, a folder or an app that was found. */
export function icon(engine: Engine, accounts: Accounts, what: string): Promise<Picture | null> {
  let had = seen.get(what)
  if (!had) {
    had = make(engine, accounts, what).catch(() => null)
    seen.set(what, had)
    // what was not there may be installed later
    void had.then(b => { if (!b) setTimeout(() => seen.delete(what), what.startsWith('source/service') ? 2000 : 600_000) })
    if (seen.size > 2000) seen.delete(seen.keys().next().value!)
  }
  return had
}

async function make(engine: Engine, accounts: Accounts, what: string): Promise<Picture | null> {
  const [kind, id = ''] = what.split('/').map(decodeURIComponent) as [string, string?]
  if (kind === 'source') {
    const p = appOf(id)
    return p ? png(await drawn(p)) : id.includes(':') ? accounts.icon(id) : null
  }
  if (kind !== 'item') return null
  const { item } = await engine.ask<Whole>('GET', `/v1/item/${Number(id)}?most=1`)
  return existsSync(item.open) ? png(await drawn(item.open)) : null
}
const png = (bytes: Buffer | null) => bytes && { bytes, mime: 'image/png' }

function appOf(id: string): string | null {
  const a = APPS[id]
  if (process.platform === 'darwin') {
    const places = ['/Applications', '/System/Applications', join(homedir(), 'Applications'), '/System/Library/CoreServices', '/System/Cryptexes/App/System/Applications', '/System/Applications/Utilities']
    return a?.mac?.flatMap(n => places.map(p => join(p, `${n}.app`))).find(existsSync) ?? null
  }
  if (process.platform === 'win32') {
    const places = [process.env.ProgramFiles, process.env['ProgramFiles(x86)'], process.env.LOCALAPPDATA, process.env.APPDATA].filter(p => p !== undefined)
    return a?.win?.flatMap(n => places.map(p => join(p, n))).find(existsSync) ?? null
  }
  const places = ['/usr/share/pixmaps', '/usr/share/icons/hicolor/128x128/apps', '/usr/share/icons/hicolor/256x256/apps', '/var/lib/flatpak/exports/share/icons/hicolor/128x128/apps']
  return a?.linux?.flatMap(n => places.map(p => join(p, `${n}.png`))).find(existsSync) ?? null
}

/** The icon the system shows for a file, a folder or an app. */
export async function drawn(path: string): Promise<Buffer | null> {
  if (process.platform === 'linux' && path.endsWith('.png')) return nativeImage.createFromPath(path).toPNG()
  if (path.endsWith('.app')) {
    // the system takes a while to draw one, so it is drawn once and kept
    const kept = join(app.getPath('userData'), 'icons', `${createHash('sha1').update(`${path} ${(await stat(path)).mtimeMs}`).digest('hex').slice(0, 20)}.png`)
    const had = await readFile(kept).catch(() => null)
    if (had) return had
    const t = await nativeImage.createThumbnailFromPath(path, { width: 128, height: 128 }).catch(() => null)
    if (t && !t.isEmpty()) {
      const png = t.toPNG()
      await mkdir(dirname(kept), { recursive: true }).then(() => writeFile(kept, png)).catch(() => {})
      return png
    }
  }
  const i = await app.getFileIcon(path, { size: process.platform === 'win32' ? 'large' : 'normal' })
  return i.isEmpty() ? null : i.toPNG({ scaleFactor: Math.max(...i.getScaleFactors()) })
}
