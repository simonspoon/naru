import { useCallback, useEffect, useRef, useState } from 'react'
import {
  audioInputs,
  chosenInput,
  DEFAULT_INPUT,
  INPUT_EVENT,
  inputLabel,
  readInputChoice,
  sameInputs,
  writeInputChoice,
  type AudioInput,
} from '../liveDevices'
import {
  applyGain,
  BAR_MS,
  blockPeak,
  clampGainPct,
  CLIP_AT,
  GOOD_FROM,
  isVoice,
  LOUD_FROM,
  MAX_GAIN_PCT,
  meterPos,
  meterZone,
  MIN_GAIN_PCT,
  PEAK_HOLD_MS,
  pushBar,
  readCompact,
  readGainPct,
  scrubGainPct,
  stepPeak,
  writeCompact,
  writeGainPct,
  type LevelBar,
} from '../micGain'
import { frameRms } from '../liveAudio'

type Reading = { pos: number; peak: number; voice: boolean; clipping: boolean }

const SILENT: Reading = { pos: 0, peak: 0, voice: false, clipping: false }

/**
 * The Mic panel (naru task 3078, docs/dock.md "Mic panel"): which microphone
 * the conversation listens through, how loud it hears the person, and the
 * gain the page applies to it. Mounted only while visible; it opens its own
 * stream on the chosen device and reads it through the same gain the live
 * capture applies, so the meter shows what Naru hears.
 *
 * Compact mode (naru task 3107) folds it into one row the height of the
 * picker: a scrolling level graph drawn behind the picker, a small scrubbable
 * gain, and the field's border glowing red on a clip.
 */
export function MicPanel() {
  const [inputs, setInputs] = useState<AudioInput[]>([])
  // The stream waits for the first device list, else a stored device would
  // read as absent and the default mic would open first.
  const canList = typeof navigator.mediaDevices?.enumerateDevices === 'function'
  const [listed, setListed] = useState(false)
  const [stored, setStored] = useState(readInputChoice)
  const [gain, setGain] = useState(readGainPct)
  const [reading, setReading] = useState<Reading>(SILENT)
  const [inUse, setInUse] = useState('')
  // Why the chosen device gave no stream, kept with the device it is about.
  const [failed, setFailed] = useState<{ device: string; message: string } | null>(null)
  const [suspended, setSuspended] = useState(false)
  const [compact, setCompact] = useState(readCompact)
  const ctxRef = useRef<AudioContext | null>(null)
  const graphRef = useRef<HTMLCanvasElement | null>(null)
  const barsRef = useRef<LevelBar[]>([])
  const gainRef = useRef(gain)
  useEffect(() => {
    gainRef.current = gain
  }, [gain])

  const chosen = chosenInput(stored, inputs)
  const noAccess = !navigator.mediaDevices?.getUserMedia
  const error = noAccess
    ? 'This browser gives no microphone access'
    : failed !== null && failed.device === chosen
      ? failed.message
      : null

  const listInputs = useCallback(() => {
    navigator.mediaDevices
      ?.enumerateDevices?.()
      .then((devices) => {
        const next = audioInputs(devices)
        setInputs((prev) => (sameInputs(prev, next) ? prev : next))
      })
      .catch(() => setInputs([]))
      .finally(() => setListed(true))
  }, [])

  useEffect(() => {
    listInputs()
    const media = navigator.mediaDevices
    media?.addEventListener?.('devicechange', listInputs)
    const follow = () => setStored(readInputChoice())
    window.addEventListener(INPUT_EVENT, follow)
    return () => {
      media?.removeEventListener?.('devicechange', listInputs)
      window.removeEventListener(INPUT_EVENT, follow)
    }
  }, [listInputs])

  // One stream, context and analyser per chosen device.
  useEffect(() => {
    if (noAccess || (canList && !listed)) return
    let running = true
    let stream: MediaStream | null = null
    let ctx: AudioContext | null = null
    let raf = 0
    void (async () => {
      try {
        stream = await navigator.mediaDevices.getUserMedia({
          audio: chosen === DEFAULT_INPUT ? true : { deviceId: { exact: chosen } },
        })
      } catch (e) {
        if (!running) return
        const name = (e as { name?: string }).name
        setInUse('')
        setFailed({
          device: chosen,
          message: name === 'NotAllowedError' ? 'Microphone access is blocked' : 'This microphone will not open',
        })
        return
      }
      if (!running) {
        stream.getTracks().forEach((t) => t.stop())
        return
      }
      setFailed(null)
      setInUse(stream.getAudioTracks()[0]?.label ?? '')
      // Permission is granted now, so the labels are real.
      listInputs()
      ctx = new AudioContext()
      ctxRef.current = ctx
      const analyser = ctx.createAnalyser()
      analyser.fftSize = 2048
      ctx.createMediaStreamSource(stream).connect(analyser)
      const buf = new Float32Array(analyser.fftSize)
      let peak = { pos: 0, at: 0 }
      let clipAt = -Infinity
      let last = performance.now()
      let bar = { pos: 0, clip: false, from: last }
      const tick = () => {
        if (!running || ctx === null) return
        setSuspended(ctx.state === 'suspended')
        const now = performance.now()
        analyser.getFloatTimeDomainData(buf)
        const block = applyGain(buf, gainRef.current)
        const rms = frameRms(block)
        const pos = meterPos(rms)
        peak = stepPeak(peak, pos, now, now - last)
        last = now
        const clipped = blockPeak(block) >= CLIP_AT
        if (clipped) clipAt = now
        bar = { pos: Math.max(bar.pos, pos), clip: bar.clip || clipped, from: bar.from }
        if (now - bar.from >= BAR_MS) {
          barsRef.current = pushBar(barsRef.current, { pos: bar.pos, clip: bar.clip })
          drawGraph(graphRef.current, barsRef.current)
          bar = { pos: 0, clip: false, from: now }
        }
        setReading({ pos, peak: peak.pos, voice: isVoice(rms), clipping: now - clipAt < PEAK_HOLD_MS })
        raf = requestAnimationFrame(tick)
      }
      raf = requestAnimationFrame(tick)
    })()
    return () => {
      running = false
      cancelAnimationFrame(raf)
      stream?.getTracks().forEach((t) => t.stop())
      if (ctx !== null) void ctx.close()
      ctxRef.current = null
      barsRef.current = []
      setReading(SILENT)
    }
  }, [chosen, noAccess, canList, listed, listInputs])

  const zone = meterZone(reading.pos)
  const setGainPct = (pct: number) => {
    setGain(pct)
    writeGainPct(pct)
  }
  const switchMode = (on: boolean) => {
    setCompact(on)
    writeCompact(on)
  }
  const picker = (
    <select
      className="mic-device-choice"
      aria-label="Microphone"
      value={chosen}
      onChange={(e) => writeInputChoice(e.target.value)}
    >
      <option value={DEFAULT_INPUT}>{inUse && chosen === DEFAULT_INPUT ? inUse : 'Default mic'}</option>
      {inputs.map((input, index) => (
        <option key={input.deviceId} value={input.deviceId}>
          {inputLabel(input, index)}
        </option>
      ))}
    </select>
  )
  const startMeter = suspended && error === null && (
    <button type="button" className="mic-start" onClick={() => void ctxRef.current?.resume()}>
      Start meter
    </button>
  )

  if (compact) {
    return (
      <div className="mic-panel compact">
        <div className={`mic-field${reading.clipping ? ' clipping' : ''}`} data-clipping={reading.clipping}>
          <canvas
            ref={graphRef}
            className="mic-graph"
            role="meter"
            aria-label="Input level"
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={Math.round(reading.pos * 100)}
            data-zone={zone}
          />
          <MicGlyph />
          {picker}
          <GainScrub gain={gain} onChange={setGainPct} />
        </div>
        <button type="button" className="mic-mode" aria-label="Full mic panel" title="Full mic panel" onClick={() => switchMode(false)}>
          <ModeGlyph compact={false} />
        </button>
        {error !== null && (
          <p className="mic-error" role="alert">
            {error}
          </p>
        )}
        {startMeter}
      </div>
    )
  }

  return (
    <div className="mic-panel">
      <div className="mic-device">
        <MicGlyph />
        {picker}
        <span className={`mic-voice${reading.voice ? ' on' : ''}`} data-voice={reading.voice}>
          Voice
        </span>
        <button type="button" className="mic-mode" aria-label="Compact mic panel" title="Compact mic panel" onClick={() => switchMode(true)}>
          <ModeGlyph compact />
        </button>
      </div>
      {error !== null ? (
        <p className="mic-error" role="alert">
          {error}
        </p>
      ) : (
        <>
          <div
            className="mic-meter"
            role="meter"
            aria-label="Input level"
            aria-valuemin={0}
            aria-valuemax={100}
            aria-valuenow={Math.round(reading.pos * 100)}
            data-zone={zone}
          >
            <div className="mic-meter-fill" style={{ clipPath: `inset(0 ${(1 - reading.pos) * 100}% 0 0)` }} />
            <div className="mic-meter-good" style={{ left: `${GOOD_FROM * 100}%`, width: `${(LOUD_FROM - GOOD_FROM) * 100}%` }} />
            <div className="mic-meter-peak" style={{ left: `${reading.peak * 100}%` }} />
          </div>
          <div className="mic-zones">
            <span className={zone === 'quiet' ? 'on' : ''} style={{ width: `${GOOD_FROM * 100}%` }}>
              Too quiet
            </span>
            <span className={`good${zone === 'good' ? ' on' : ''}`} style={{ width: `${(LOUD_FROM - GOOD_FROM) * 100}%` }}>
              Good
            </span>
            <span className={`loud${zone === 'loud' ? ' on' : ''}`}>Loud</span>
          </div>
          {startMeter}
        </>
      )}
      <label className="mic-gain">
        <span className="mic-gain-label">Gain</span>
        <input
          type="range"
          aria-label="Gain"
          min={MIN_GAIN_PCT}
          max={MAX_GAIN_PCT}
          step={5}
          value={gain}
          onChange={(e) => setGainPct(Number(e.target.value))}
          onDoubleClick={() => setGainPct(100)}
          title="Double-click for 100%"
        />
        <span className="mic-gain-pct">{gain}%</span>
      </label>
      <div className={`mic-clip${reading.clipping ? ' on' : ''}`} data-clipping={reading.clipping}>
        <i />
        {reading.clipping ? 'Clipping' : 'Clip: none'}
      </div>
    </div>
  )
}

function MicGlyph() {
  return (
    <svg className="mic-glyph" viewBox="0 0 24 24" aria-hidden="true">
      <rect x="9" y="3" width="6" height="11" rx="3" />
      <path d="M5 11a7 7 0 0 0 14 0M12 18v3" />
    </svg>
  )
}

/** The compact gain: drag the ↔ sideways (double-click resets to 100%), or
 *  type a percent (Enter or leaving the field applies it; arrows step 5). */
function GainScrub({ gain, onChange }: { gain: number; onChange: (pct: number) => void }) {
  const [draft, setDraft] = useState<string | null>(null)
  const drag = useRef<{ x: number; pct: number } | null>(null)
  const dropDraft = useRef(false)
  const commit = () => {
    const typed = dropDraft.current ? null : draft
    dropDraft.current = false
    if (typed !== null && typed.trim() !== '' && Number.isFinite(Number(typed))) onChange(clampGainPct(typed))
    setDraft(null)
  }
  return (
    <span className="mic-scrub">
      <span
        className="mic-scrub-handle"
        aria-hidden="true"
        title="Drag to change gain, double-click for 100%"
        onPointerDown={(e) => {
          e.preventDefault()
          e.currentTarget.setPointerCapture(e.pointerId)
          setDraft(null)
          drag.current = { x: e.clientX, pct: gain }
        }}
        onPointerMove={(e) => {
          if (drag.current === null) return
          const pct = scrubGainPct(drag.current.pct, e.clientX - drag.current.x)
          if (pct !== gain) onChange(pct)
        }}
        onPointerUp={() => (drag.current = null)}
        onPointerCancel={() => (drag.current = null)}
        onDoubleClick={() => onChange(100)}
      >
        ↔
      </span>
      <input
        type="text"
        inputMode="numeric"
        aria-label="Gain percent"
        value={draft ?? String(gain)}
        onChange={(e) => setDraft(e.target.value)}
        onBlur={commit}
        onKeyDown={(e) => {
          if (e.key === 'Enter') e.currentTarget.blur()
          else if (e.key === 'Escape') {
            dropDraft.current = true
            e.currentTarget.blur()
          } else if (e.key === 'ArrowUp' || e.key === 'ArrowDown') {
            e.preventDefault()
            setDraft(null)
            onChange(clampGainPct(gain + (e.key === 'ArrowUp' ? 5 : -5)))
          }
        }}
      />
      %
    </span>
  )
}

/** Draw the compact graph: newest bar at the right, one bar per `BAR_MS`,
 *  coloured by meter zone and red where it clipped, over a faint Good band. */
function drawGraph(canvas: HTMLCanvasElement | null, bars: LevelBar[]) {
  if (canvas === null) return
  const dpr = window.devicePixelRatio || 1
  const w = Math.round(canvas.clientWidth * dpr)
  const h = Math.round(canvas.clientHeight * dpr)
  const g = w > 0 && h > 0 ? canvas.getContext('2d') : null
  if (g === null) return
  if (canvas.width !== w) canvas.width = w
  if (canvas.height !== h) canvas.height = h
  const css = getComputedStyle(canvas)
  const color = (name: string) => css.getPropertyValue(name).trim()
  const fill = { quiet: color('--cyan'), good: color('--green'), loud: color('--amber'), clip: color('--red') }
  g.clearRect(0, 0, w, h)
  g.globalAlpha = 0.1
  g.fillStyle = fill.good
  g.fillRect(0, h * (1 - LOUD_FROM), w, h * (LOUD_FROM - GOOD_FROM))
  const barW = 3 * dpr
  const step = 4 * dpr
  let x = w - barW
  for (let i = bars.length - 1; i >= 0 && x > -barW; i--, x -= step) {
    const b = bars[i]
    g.fillStyle = b.clip ? fill.clip : fill[meterZone(b.pos)]
    g.globalAlpha = b.clip ? 0.8 : 0.45
    const bh = Math.max(dpr, b.pos * h)
    g.fillRect(x, h - bh, barW, bh)
  }
  g.globalAlpha = 1
}

/** Arrows in (to compact) or out (to the full panel). */
function ModeGlyph({ compact }: { compact: boolean }) {
  return (
    <svg className="mic-mode-glyph" viewBox="0 0 24 24" aria-hidden="true">
      {compact ? <path d="M4 4l6 6M10 5v5H5M20 20l-6-6M14 19v-5h5" /> : <path d="M10 10L4 4M4 9V4h5M14 14l6 6M20 15v5h-5" />}
    </svg>
  )
}
