import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import '@fontsource/inter/400.css'
import '@fontsource/inter/500.css'
import '@fontsource/inter/600.css'
import '@fontsource/share-tech-mono/400.css'
import './theme.css'
import './dashboard.css'
import { App } from './App'
import { setCurrentRoute } from './nav'
import { naru } from './sdk'

// Nothing renders before the page has answered the SDK's hello: `surface` and
// `route` are undefined until then.
const root = document.getElementById('root')!
naru()
  .ready.then((sdk) => {
    if (sdk.surface !== undefined) document.documentElement.dataset.surface = sdk.surface
    setCurrentRoute(sdk.route ?? '')
    sdk.onRoute(setCurrentRoute)
    createRoot(root).render(
      <StrictMode>
        <App />
      </StrictMode>,
    )
  })
  .catch((e: unknown) => {
    root.textContent = e instanceof Error ? e.message : String(e)
  })
