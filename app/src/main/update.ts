import { spawn } from 'node:child_process'
import { dirname } from 'node:path'
import type { Engine } from './engine'
import { QUIET, program } from './login'

/** Nobody has touched the computer for so long, in seconds: then nobody sees Crowler end and come back. */
export const STILL = 300

/**
 * A command that opens Crowler as it is open now, and ends when that ends. `quiet`: it stays in the background, and takes
 * the keys from no other app.
 */
export function opens(quiet: boolean, system: NodeJS.Platform = process.platform, me = program(), words = process.argv.slice(1), env = process.env): string[] {
  const args = [...words.filter(w => w !== QUIET), ...(quiet ? [QUIET] : [])]
  if (system !== 'darwin') return [me, ...args]
  // a Mac opens it with nothing of what surrounds this one, and only a trial has set something there
  const own = Object.entries(env).filter(([k]) => k.startsWith('CROWLER_')).flatMap(([k, v]) => ['--env', `${k}=${v}`])
  return ['/usr/bin/open', '-n', '-W', ...(quiet ? ['-g'] : []), ...own, '-a', me.replace(/\/Contents\/MacOS\/[^/]+$/, ''), ...(args.length ? ['--args', ...args] : [])]
}

/** Starts the helper that puts the new version in place, which it does as soon as Crowler has ended. Then it opens it. */
export async function handOver(engine: Engine, open: string[]): Promise<void> {
  const { helper, plan } = await engine.ask<{ helper: string; plan: object }>('POST', '/v1/update', { do: 'install' })
  const c = spawn(helper, ['swap'], { cwd: dirname(helper), detached: true, stdio: ['pipe', 'ignore', 'ignore'], windowsHide: true })
  await new Promise<void>((go, no) => { c.once('spawn', go); c.once('error', () => no(new Error('The new version could not be put in place: its helper did not start. Quit Crowler, open it again, and try once more.'))) })
  // this line stays open until Crowler has ended, which is how the helper knows
  c.stdin.write(`${JSON.stringify({ ...plan, open })}\n`)
  c.unref()
}
