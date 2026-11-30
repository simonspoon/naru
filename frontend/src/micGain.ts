/**
 * The Mic panel's logic (naru task 3078, docs/dock.md "Mic panel"): the input
 * gain the page applies to what it hears, and how a level reads on the meter.
 *
 * The gain is the page's own, not the operating system's: every browser
 * capture path in `LiveHub.tsx` (`openPcmCapture`, the barge-in listener)
 * multiplies its samples by it before the VAD, the meter or a transcription
 * sees them, so the slider changes what Naru hears and nothing else on the
 * machine. A native host (naru-mac) owns its microphone itself and is not
 * affected. Machine-local, like the chosen input (`liveDevices.ts`).
 */

import { DEFAULT_VAD } from './liveVad'

const KEY = 'naru.mic.gain'

export const MIN_GAIN_PCT = 0
export const MAX_GAIN_PCT = 300
export const DEFAULT_GAIN_PCT = 100

/** A stored or typed percent made safe: a whole number in range, else 100. */
export function clampGainPct(raw: unknown): number {
  const n = typeof raw === 'string' && raw.trim() !== '' ? Number(raw) : raw
  if (typeof n !== 'number' || !Number.isFinite(n)) return DEFAULT_GAIN_PCT
  return Math.min(MAX_GAIN_PCT, Math.max(MIN_GAIN_PCT, Math.round(n)))
}

let current: number | null = null

/** The remembered gain in percent (100 = unchanged). */
export function readGainPct(): number {
  if (current === null) {
    try {
      current = clampGainPct(localStorage.getItem(KEY))
    } catch {
      current = DEFAULT_GAIN_PCT
    }
  }
  return current
}

/** Remember a gain; readers call `readGainPct` per block, so it applies at once. */
export function writeGainPct(pct: number): void {
  current = clampGainPct(pct)
  try {
    if (current === DEFAULT_GAIN_PCT) localStorage.removeItem(KEY)
    else localStorage.setItem(KEY, String(current))
  } catch {
    // Storage refused: the gain still holds for this page.
  }
}

/**
 * One captured block at `pct`: the same array at 100%, else a scaled copy
 * clipped to [-1, 1], which is what a too-high gain really does to audio.
 */
export function applyGain(samples: Float32Array, pct: number): Float32Array {
  if (pct === DEFAULT_GAIN_PCT) return samples
  const g = pct / 100
  const out = new Float32Array(samples.length)
  for (let i = 0; i < samples.length; i++) {
    const v = samples[i] * g
    out[i] = v > 1 ? 1 : v < -1 ? -1 : v
  }
  return out
}

/** The meter spans -60..0 dBFS of RMS. */
const FLOOR_DB = -60

/** Where an RMS level sits on the meter, 0..1. */
export function meterPos(rms: number): number {
  if (!(rms > 0)) return 0
  const db = 20 * Math.log10(rms)
  return Math.min(1, Math.max(0, (db - FLOOR_DB) / -FLOOR_DB))
}

/** The meter's zone edges, as fractions of its width: GOOD is the band
 *  between. `.mic-meter`'s gradients in App.css repeat them (and 94%, where
 *  Loud turns red). */
export const GOOD_FROM = 0.55
export const LOUD_FROM = 0.82

export type MeterZone = 'quiet' | 'good' | 'loud'

/** The zone a meter position falls in. */
export function meterZone(pos: number): MeterZone {
  if (pos < GOOD_FROM) return 'quiet'
  if (pos < LOUD_FROM) return 'good'
  return 'loud'
}

/** Whether this level is speech to the conversation's VAD (its onset). */
export function isVoice(rms: number): boolean {
  return rms >= DEFAULT_VAD.onsetRms
}

/** A sample this close to full scale is counted as clipping. */
export const CLIP_AT = 0.99

/** The largest absolute sample of a block. */
export function blockPeak(samples: Float32Array): number {
  let peak = 0
  for (let i = 0; i < samples.length; i++) {
    const a = Math.abs(samples[i])
    if (a > peak) peak = a
  }
  return peak
}

/** How long the peak mark and the clip light hold. */
export const PEAK_HOLD_MS = 1500
/** How fast a held peak falls once its hold is over, in meter widths a second. */
export const PEAK_FALL_PER_S = 0.5

/** The peak mark after one frame: a higher level takes it, else it holds, then falls. */
export function stepPeak(
  peak: { pos: number; at: number },
  pos: number,
  now: number,
  dtMs: number,
): { pos: number; at: number } {
  if (pos >= peak.pos) return { pos, at: now }
  if (now - peak.at < PEAK_HOLD_MS) return peak
  return { pos: Math.max(pos, peak.pos - (PEAK_FALL_PER_S * dtMs) / 1000), at: peak.at }
}

const COMPACT_KEY = 'naru.mic.compact'

/** Whether the Mic panel shows its one-row compact mode (naru task 3107). */
export function readCompact(): boolean {
  try {
    return localStorage.getItem(COMPACT_KEY) === '1'
  } catch {
    return false
  }
}

/** Remember the Mic panel's mode; the full panel is the default, kept as absence. */
export function writeCompact(on: boolean): void {
  try {
    if (on) localStorage.setItem(COMPACT_KEY, '1')
    else localStorage.removeItem(COMPACT_KEY)
  } catch {
    // Storage refused: the mode still holds while the panel is mounted.
  }
}

/** Pixels of horizontal drag per 1% of gain on the compact scrubber. */
export const SCRUB_PX_PER_PCT = 1

/** The gain after dragging the compact scrubber `dx` pixels from `startPct`:
 *  in 5% steps, like the slider, and clamped to its range. */
export function scrubGainPct(startPct: number, dx: number): number {
  return clampGainPct(Math.round((startPct + dx / SCRUB_PX_PER_PCT) / 5) * 5)
}

/** One bar of the compact graph: the loudest meter position over its slice
 *  of time, and whether any sample in it clipped. */
export type LevelBar = { pos: number; clip: boolean }

/** How much time one graph bar covers. */
export const BAR_MS = 50
/** How many bars the graph remembers (more than the widest field shows). */
export const MAX_BARS = 240

/** The graph's bars with `bar` appended, the oldest dropped past `MAX_BARS`. */
export function pushBar(bars: LevelBar[], bar: LevelBar): LevelBar[] {
  const next = bars.length >= MAX_BARS ? bars.slice(bars.length - MAX_BARS + 1) : bars.slice()
  next.push(bar)
  return next
}
