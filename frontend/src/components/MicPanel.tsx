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
  blockPeak,
  CLIP_AT,
  GOOD_FROM,
  isVoice,
  LOUD_FROM,
  MAX_GAIN_PCT,
  meterPos,
  meterZone,
  MIN_GAIN_PCT,
  PEAK_HOLD_MS,
  readGainPct,
  stepPeak,
  writeGainPct,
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
  const ctxRef = useRef<AudioContext | null>(null)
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
        if (blockPeak(block) >= CLIP_AT) clipAt = now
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
      setReading(SILENT)
    }
  }, [chosen, noAccess, canList, listed, listInputs])

  const zone = meterZone(reading.pos)

  return (
    <div className="mic-panel">
      <div className="mic-device">
        <MicGlyph />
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
        <span className={`mic-voice${reading.voice ? ' on' : ''}`} data-voice={reading.voice}>
          Voice
        </span>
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
          {suspended && (
            <button type="button" className="mic-start" onClick={() => void ctxRef.current?.resume()}>
              Start meter
            </button>
          )}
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
          onChange={(e) => {
            const pct = Number(e.target.value)
            setGain(pct)
            writeGainPct(pct)
          }}
          onDoubleClick={() => {
            setGain(100)
            writeGainPct(100)
          }}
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
