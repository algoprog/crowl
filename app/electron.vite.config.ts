import { resolve } from 'node:path'
import react from '@vitejs/plugin-react'
import { defineConfig } from 'electron-vite'

const at = (p: string) => resolve(import.meta.dirname, p)
const alias = { '@shared': at('src/shared') }

export default defineConfig({
  main: { resolve: { alias }, build: { rollupOptions: { input: at('src/main/index.ts') } } },
  // the page's side of the bridge runs in a sandbox, which only takes the older module form
  preload: { resolve: { alias }, build: { rollupOptions: { input: at('src/preload/index.ts'), output: { format: 'cjs', entryFileNames: 'index.cjs' } } } },
  renderer: {
    root: at('src/renderer'),
    base: './',
    resolve: { alias },
    plugins: [react()],
    server: { port: 5178, strictPort: true, hmr: { protocol: 'ws', host: 'localhost', port: 5178 } },
    build: { modulePreload: false, rollupOptions: { input: { index: at('src/renderer/index.html'), settings: at('src/renderer/settings.html'), signin: at('src/renderer/signin.html') } } },
  },
})
