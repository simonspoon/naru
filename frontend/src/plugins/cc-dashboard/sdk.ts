// The part of `window.naru` (src/core/plugins/sdk.js, docs/plugins.md section
// 5) this bundle uses. The SDK is a classic script the page loads before the
// module script, so the global exists by the time this code runs; `surface`,
// `route` and `theme` are valid only after `ready` resolves.

export interface NaruSdk {
  ready: Promise<NaruSdk>
  surface: 'page' | 'panel' | 'embed' | undefined
  route: string | undefined
  call(method: string, params?: Record<string, unknown>): Promise<unknown>
  onRoute(fn: (route: string) => void): () => void
  setRoute(rest: string): Promise<void>
  navigate(hash: string): Promise<void>
  setContext(ctx: { label?: string; detail?: string }): Promise<void>
}

declare global {
  interface Window {
    naru: NaruSdk
  }
}

export const naru = (): NaruSdk => window.naru
