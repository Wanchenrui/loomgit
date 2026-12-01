import path from 'node:path'
import { readFileSync } from 'node:fs'
import react from '@vitejs/plugin-react'
import { defineConfig, type Plugin } from 'vite'

const browserCache: Plugin = {
  name: 'loomgit-offline-assets',
  apply: 'build',
  generateBundle(_options, bundle) {
    const assets = Object.keys(bundle)
    const version = assets.filter((name) => name.startsWith('assets/')).sort().map((name) => path.posix.basename(name)).join(':')
    const worker = readFileSync(new URL('./src/sw.js', import.meta.url), 'utf8').replace('__LOOMGIT_ASSET_VERSION__', version)
    this.emitFile({ type: 'asset', fileName: 'sw.js', source: worker })
    this.emitFile({ type: 'asset', fileName: 'offline-assets.json', source: JSON.stringify(assets) })
  },
}

export default defineConfig({
  base: './',
  plugins: [react(), browserCache],
  server: { host: '127.0.0.1', port: 3000, strictPort: true },
  resolve: { alias: { '@': path.resolve(__dirname, 'src') } },
})
