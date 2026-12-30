import { spawn } from 'node:child_process'
import { existsSync } from 'node:fs'
import { homedir } from 'node:os'
import { delimiter, isAbsolute, join } from 'node:path'
import { ClipboardItem, clipboard, nativeImage, shell } from 'electron'
import type { Action, Config, Item, OpenHow, Whole } from '@shared/types'
import type { Engine } from './engine'
import { drawn } from './icons'
import type { Search } from './windows'

/** Addresses that are handed to the system. Any other kind could start something the user never meant. */
const SAFE = new Set(['http', 'https', 'mailto', 'mid', 'tel', 'message', 'imessage', 'sms', 'whatsapp', 'tg', 'slack', 'msteams', 'discord', 'notion', 'linear', 'figma', 'things', 'bear', 'omnifocus', 'obsidian', 'logseq', 'joplin', 'dayone', 'notes', 'mobilenotes', 'ibooks', 'zotero', 'ical', 'calshow', 'addressbook', 'x-apple-reminderkit', 'photos', 'photos-navigation', 'podcasts', 'pcast', 'vscode', 'vscode-insiders', 'cursor', 'windsurf', 'zed', 'claude', 'codex', 'hydor', 'spotify', 'things3', 'todoist', 'evernote', 'anki', 'calibre'])

const schemeOf = (a: string) => /^([a-z][a-z0-9+.-]+):/i.exec(a)?.[1]?.toLowerCase() ?? ''

export async function openAddress(url: string): Promise<string> {
  if (url.startsWith('file:') || !SAFE.has(schemeOf(url))) return 'Crowler does not open addresses of this kind.'
  try { await shell.openExternal(url); return '' } catch { return 'No app on this computer opens this.' }
}

async function openItem(i: Item, how: OpenHow, w: Search): Promise<string> {
  if (!isAbsolute(i.open)) {
    if (!i.open && i.source.startsWith('private:')) return `This is on ${typeof i.extra.computer === 'string' ? `“${i.extra.computer}”` : 'another of your computers'}. Here is only what Crowler knows of it.`
    if (!i.open) return 'There is nothing to open here: it is only kept in Crowler.'
    return openAddress(i.open)
  }
  if (!existsSync(i.open)) return 'It is no longer where Crowler found it.'
  if (how === 'folder') { shell.showItemInFolder(i.open); return '' }
  if (how === 'look' && process.platform === 'darwin') { w.preview(i.open, i.title); return '' }
  return shell.openPath(i.open)
}

/** Opens what was found, and notes it, so that what is used comes first next time. */
export async function open(engine: Engine, w: Search, id: number, how: OpenHow, words: string): Promise<string> {
  const { item } = await engine.ask<Whole>('GET', `/v1/item/${id}?most=1`)
  const wrong = await openItem(item, how, w)
  if (!wrong && how !== 'look') {
    w.hide()
    void engine.ask('POST', `/v1/item/${id}/opened`, { words }).catch(() => {})
  }
  return wrong
}

/** Where programs are looked for. One that was started from the Dock is not told of those the user has installed for a terminal. */
const PATH = [...new Set([...(process.env.PATH ?? '').split(delimiter), ...(process.platform === 'win32' ? [] : ['/opt/homebrew/bin', '/usr/local/bin', '/opt/local/bin', join(homedir(), '.local/bin')])])].filter(Boolean).join(delimiter)

/** Runs an action of the user's own. What fills its places is handed over as it is, never through a shell. */
export async function act(engine: Engine, w: Search, c: Config, id: number, n: number): Promise<string> {
  const a: Action | undefined = c.actions[n]
  if (!a) return 'There is no such action any more.'
  const { item, chunks } = await engine.ask<Whole>('GET', `/v1/item/${id}?most=60`)
  const file = isAbsolute(item.open)
  const values: Record<string, string> = { path: file ? item.open : '', url: file ? '' : item.open, title: item.title, text: chunks.map(c => c.text).join('\n\n') }
  const fill = (s: string, f = (x: string) => x) => s.replace(/\{(path|url|title|text)\}/g, (_, k: string) => f(values[k] ?? ''))
  if (a.open) return openAddress(fill(a.open, encodeURIComponent))
  const [program, ...rest] = a.run.map(s => fill(s))
  if (!program) return `“${a.name}” has nothing to run.`
  return new Promise(done => {
    const p = spawn(program, rest, { detached: true, stdio: 'ignore', cwd: homedir(), env: { ...process.env, PATH } })
    p.once('error', () => done(`“${program}” could not be started.`))
    p.once('spawn', () => { p.unref(); w.hide(); done('') })
  })
}

export async function copyPicture(engine: Engine, id: number, chunk: number): Promise<string> {
  const r = await engine.fetch(chunk ? `/v1/picture/${chunk}?most=4096` : `/v1/item/${id}/picture?most=4096`)
  if (!r.ok) return 'This picture cannot be read.'
  const png = nativeImage.createFromBuffer(Buffer.from(await r.arrayBuffer())).toPNG()
  await clipboard.write([new ClipboardItem({ 'image/png': new Blob([new Uint8Array(png)], { type: 'image/png' }) })])
  return ''
}

/** Something has to hang on the pointer, or macOS lets nothing be dragged: a clear dot, when a file has no icon. */
const DOT = 'data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNgYGBgAAAABQABpfZFQAAAAABJRU5ErkJggg=='
/** A file dragged out of the results, into a mail or a folder. */
export async function drag(engine: Engine, w: Search, id: number): Promise<void> {
  const { item } = await engine.ask<Whole>('GET', `/v1/item/${id}?most=1`)
  if (!isAbsolute(item.open) || !existsSync(item.open)) return
  const png = await drawn(item.open).catch(() => null)
  const icon = png ? nativeImage.createFromBuffer(png).resize({ width: 48 }) : nativeImage.createFromDataURL(DOT)
  w.win.webContents.startDrag({ file: item.open, icon })
}
