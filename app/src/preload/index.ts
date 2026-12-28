import { contextBridge, ipcRenderer, webUtils } from 'electron'
import { glass } from '@shared/glass'
import type { Told } from '@shared/types'

/** All a window can do beyond its own page: ask for one of the things the app offers, and hear what it tells. */
contextBridge.exposeInMainWorld('crowler', {
  ask: (name: string, ...a: unknown[]) => ipcRenderer.invoke('ask', name, ...a),
  told: (on: (t: Told) => void) => {
    const f = (_e: unknown, t: Told) => on(t)
    ipcRenderer.on('told', f)
    return () => { ipcRenderer.off('told', f) }
  },
  platform: process.platform,
  glass,
  pathOf: (f: File) => webUtils.getPathForFile(f),
})
