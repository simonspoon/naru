import { useSyncExternalStore } from 'react'
import { currentLiveAmbient, subscribeLiveAmbient } from '../liveAmbient'

/**
 * The "Ambient is listening" badge (naru task 2375): whether the audio server
 * reports ambient on, on every page, linking to what it hears. It lives in the
 * header, the old sidebar being gone (naru task 3173), and reads the flag
 * `LiveHub` publishes from its own /api/live poll (naru task 2828) rather than
 * polling again.
 */
export function AmbientBadge({ active }: { active: boolean }) {
  const ambient = useSyncExternalStore(subscribeLiveAmbient, currentLiveAmbient)
  if (!ambient) return null
  return (
    <a
      className={`ambient-badge${active ? ' active' : ''}`}
      href="#/ambient"
      title="Ambient is listening — open what it hears"
      aria-label="Ambient is listening"
    >
      <span className="live-dot on" />
    </a>
  )
}
