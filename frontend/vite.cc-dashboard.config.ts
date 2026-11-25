// The CC Dashboard's plugin UI: a second, static Vite build whose output
// (dist-plugins/cc-dashboard) is the folder the plugin's `ui.dir` serves in the
// sandboxed frame (naru task 3025, docs/plugins.md section 5). Relative asset
// URLs (`base: './'`) because the frame loads it from
// /plugins/cc-dashboard/ui/; no inline script, which the frame's CSP refuses.
// `index.html` loads /plugins/sdk.js itself as a classic script, which Vite
// leaves alone. Run by `npm run build` after the app's own build.
import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import { fileURLToPath } from 'node:url'

const root = fileURLToPath(new URL('./src/plugins/cc-dashboard', import.meta.url))

export default defineConfig({
  root,
  base: './',
  plugins: [react()],
  build: {
    outDir: fileURLToPath(new URL('./dist-plugins/cc-dashboard', import.meta.url)),
    emptyOutDir: true,
    // The preload polyfill would fetch(); the frame's CSP forbids it and a
    // single-entry page has nothing to preload.
    modulePreload: false,
    // The app's target (vite.config.ts): the floor that keeps older iOS working.
    target: ['es2020', 'safari13', 'ios13'],
  },
})
