import { existsSync } from 'node:fs'
import { registerHooks } from 'node:module'
import { fileURLToPath } from 'node:url'

/** Lets Node read the app's sources as they are: imports there leave out the ending of the file. */
registerHooks({
  resolve(name, from, next) {
    if (/^\.\.?\//.test(name) && from.parentURL) {
      const at = new URL(name, from.parentURL)
      for (const end of ['.ts', '/index.ts']) if (existsSync(fileURLToPath(at) + end)) return next(at.href + end, from)
    }
    return next(name, from)
  },
})
