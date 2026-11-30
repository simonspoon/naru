import { beforeEach, describe, expect, it } from 'vitest'
import {
  applyGain,
  blockPeak,
  clampGainPct,
  DEFAULT_GAIN_PCT,
  isVoice,
  MAX_BARS,
  MAX_GAIN_PCT,
  meterPos,
  meterZone,
  PEAK_HOLD_MS,
  pushBar,
  readCompact,
  readGainPct,
  scrubGainPct,
  stepPeak,
  writeCompact,
  writeGainPct,
} from './micGain'

describe('clampGainPct', () => {
  it('keeps a whole percent in range and defaults the rest to 100', () => {
    expect(clampGainPct('150')).toBe(150)
    expect(clampGainPct(62.4)).toBe(62)
    expect(clampGainPct(-5)).toBe(0)
    expect(clampGainPct(999)).toBe(300)
    expect(clampGainPct(null)).toBe(DEFAULT_GAIN_PCT)
    expect(clampGainPct('')).toBe(DEFAULT_GAIN_PCT)
    expect(clampGainPct('loud')).toBe(DEFAULT_GAIN_PCT)
  })
})

describe('readGainPct / writeGainPct', () => {
  beforeEach(() => localStorage.clear())
  it('remembers a gain and forgets 100', () => {
    writeGainPct(180)
    expect(readGainPct()).toBe(180)
    expect(localStorage.getItem('naru.mic.gain')).toBe('180')
    writeGainPct(100)
    expect(localStorage.getItem('naru.mic.gain')).toBeNull()
    expect(readGainPct()).toBe(100)
  })
})

describe('applyGain', () => {
  it('returns the same block at 100%', () => {
    const block = new Float32Array([0.1, -0.2])
    expect(applyGain(block, 100)).toBe(block)
  })
  it('scales a copy and clips it to full scale', () => {
    const block = new Float32Array([0.1, -0.4, 0.6])
    const out = applyGain(block, 200)
    expect(Array.from(out).map((v) => Number(v.toFixed(3)))).toEqual([0.2, -0.8, 1])
    expect(block[2]).toBeCloseTo(0.6)
    expect(Array.from(applyGain(block, 0))).toEqual([0, -0, 0])
  })
})

describe('meter', () => {
  it('maps -60..0 dBFS onto 0..1', () => {
    expect(meterPos(0)).toBe(0)
    expect(meterPos(1)).toBe(1)
    expect(meterPos(0.001)).toBeCloseTo(0)
    expect(meterPos(0.1)).toBeCloseTo(2 / 3)
    expect(meterPos(2)).toBe(1)
  })
  it('names the zone a position is in', () => {
    expect(meterZone(0.3)).toBe('quiet')
    expect(meterZone(0.55)).toBe('good')
    expect(meterZone(0.81)).toBe('good')
    expect(meterZone(0.82)).toBe('loud')
  })
  it('lights Voice at the VAD onset', () => {
    expect(isVoice(0.019)).toBe(false)
    expect(isVoice(0.02)).toBe(true)
  })
  it('finds the largest absolute sample', () => {
    expect(blockPeak(new Float32Array([0.2, -0.9, 0.5]))).toBeCloseTo(0.9)
    expect(blockPeak(new Float32Array([]))).toBe(0)
  })
})

describe('stepPeak', () => {
  it('rises at once, holds, then falls', () => {
    let p = stepPeak({ pos: 0, at: 0 }, 0.8, 1000, 16)
    expect(p).toEqual({ pos: 0.8, at: 1000 })
    p = stepPeak(p, 0.2, 1000 + PEAK_HOLD_MS - 1, 16)
    expect(p.pos).toBe(0.8)
    p = stepPeak(p, 0.2, 1000 + PEAK_HOLD_MS + 100, 100)
    expect(p.pos).toBeCloseTo(0.75)
    p = stepPeak(p, 0.2, 1000 + PEAK_HOLD_MS + 10000, 10000)
    expect(p.pos).toBe(0.2)
  })
})

describe('readCompact / writeCompact', () => {
  beforeEach(() => localStorage.clear())
  it('defaults to the full panel and remembers compact as the only stored value', () => {
    expect(readCompact()).toBe(false)
    writeCompact(true)
    expect(readCompact()).toBe(true)
    expect(localStorage.getItem('naru.mic.compact')).toBe('1')
    writeCompact(false)
    expect(readCompact()).toBe(false)
    expect(localStorage.getItem('naru.mic.compact')).toBeNull()
  })
})

describe('scrubGainPct', () => {
  it('moves in 5% steps and stays in range', () => {
    expect(scrubGainPct(100, 0)).toBe(100)
    expect(scrubGainPct(100, 12)).toBe(110)
    expect(scrubGainPct(100, -13)).toBe(85)
    expect(scrubGainPct(250, 400)).toBe(MAX_GAIN_PCT)
    expect(scrubGainPct(20, -400)).toBe(0)
  })
})

describe('pushBar', () => {
  it('appends without mutating and keeps at most MAX_BARS', () => {
    const one = pushBar([], { pos: 0.5, clip: false })
    const two = pushBar(one, { pos: 1, clip: true })
    expect(one).toHaveLength(1)
    expect(two).toEqual([
      { pos: 0.5, clip: false },
      { pos: 1, clip: true },
    ])
    let bars: { pos: number; clip: boolean }[] = []
    for (let i = 0; i < MAX_BARS + 5; i++) bars = pushBar(bars, { pos: i, clip: false })
    expect(bars).toHaveLength(MAX_BARS)
    expect(bars[0].pos).toBe(5)
    expect(bars[MAX_BARS - 1].pos).toBe(MAX_BARS + 4)
  })
})
