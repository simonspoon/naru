import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from 'react'
import { mainFloor, mainIsCollapsed } from '../mainCollapse'
import { createPortal } from 'react-dom'
import * as dockHosts from '../lib/dockHosts'
import { NaruMark } from './NaruMark'
import { LiveOrb, OrbHeaderControls, OrbPanel } from './LiveOrb'
import { LiveBoardPanel, type InkFlatten } from './LiveBoardPanel'
import {
  claimLiveSpeaker,
  leaveLiveSpeaker,
  requestLiveAmbient,
  createLiveBoard,
  getLiveBoardHistory,
  pinLiveBoard,
  getListen,
  getLive,
  getLiveConfig,
  listAllAgents,
  listProjects,
  liveSpeakUrl,
  liveTurnInkUrl,
  getLiveBoardInkState,
  putLiveBoardInkState,
  markLiveTurnPlayed,
  reportLiveRoute,
  sendLiveNotice,
  sendLiveUtterance,
  startLive,
  stopLive,
  restartLiveAgent,
  transcribeAudio,
  interruptLive,
  transcribeStatus,
  getVoiceGuard,
} from '../api'
import { imageFilesFromClipboard } from '../clipboardFiles'
import {
  capturesAudio,
  dropBefore,
  frameRms,
  isMicRefusal,
  PCM_WORKLET_SOURCE,
  TARGET_SAMPLE_RATE,
  toBase64,
  wavFromFrames,
  type CapturedFrame,
} from '../liveAudio'
import {
  boardSeenFor,
  emptyBoardHistory,
  foldFirstPage,
  foldOlderPage,
  mergeBoards,
  newestBoardId,
  olderCursor,
  type BoardHistory,
} from '../liveBoard'
import { autoSendIdleMs, fragmentGraceMs, silenceWaitMs } from '../liveCapture'
import { currentContext, sameContext, subscribeContext } from '../liveContext'
import { pageStale, requestBuildCheck, subscribeStale } from '../buildCheck'
import { agentsLabel, openAgents, sectionFor, viewLine } from '../liveView'
import { mayHold, SegmentChain } from '../liveDrain'
import { DiscardLedger, liveCancelVerdict, micCapturing } from '../liveCancel'
import {
  deserializeInk,
  emptyInkBook,
  hydrateInk,
  frozenBoard,
  inkCarrier,
  markInkSent,
  pendingInk,
  pruneInk,
  serializeInk,
  type BoardInk,
  type InkBook,
} from '../liveInk'
import { isPausePhrase } from '../livePausePhrase'
import { shouldInterruptAgent } from '../liveInterrupt'
import { mediaForTurn, type StagedImage } from '../livePastedImage'
import {
  liveClientId,
  needsSpeakerRefresh,
  spokenTurnVerdict,
} from '../liveSpeaker'
import {
  audioInputs,
  chosenInput,
  DEFAULT_INPUT,
  INPUT_EVENT,
  inputLabel,
  offersInputChoice,
  readInputChoice,
  sameInputs,
  writeInputChoice,
  type AudioInput,
} from '../liveDevices'
import { appendHeard, draftTurn, readAutoSend, writeAutoSend } from '../liveDraftMode'
import { applyGain, readGainPct } from '../micGain'
import { MIN_MAIN_WIDTH } from '../agentSidebarWidth'
import { chordLabel, matchesShortcut } from '../keymap'
import { useKeymap } from '../keymapStore'
import { parseBoardKey } from '../liveBoardKeys'
import { elapsedLabel, endsInHead } from '../liveHead'
import { headMeta, quietHint, taskHash, taskSegments, turnSegments } from '../liveChat'
import { headerIndicator } from '../liveIndicator'
import { setLiveMarkFeed } from '../liveMarkFeed'
import { setLiveAmbient } from '../liveAmbient'
import { COMPOSER_HIDE_DELAY_MS, composerShown, inRevealZone } from '../liveComposerReveal'
import { offerGlows, offerTitle } from '../liveOffer'
import {
  IDLE,
  armedState,
  MAX_ARMED_MS,
  createThinkingCue,
  nextThinking,
  type ThinkingCue,
  type ThinkingState,
} from '../liveThinkingCue'
import {
  buildVocabulary,
  correctVocabulary,
  isBlockingError,
  HEARING_HOLD_MS,
  LISTEN_CHORD,
  enterHoldsForRecording,
  heldFlush,
  HELD_MAX,
  heldWith,
  listenPath,
  MESA_VOCABULARY,
  readResults,
  recognitionCtor,
  recognizesSpeech,
  shouldBargeIn,
  shouldFlushSilence,
  speechHeardAt,
  shouldListen,
  showsHearing,
  statusPill,
  unavailableBanner,
  utteranceFrom,
  type ListenPath,
  type SpeechRecognitionLike,
  type Vocabulary,
} from '../liveRecognition'
import {
  isLive,
  listenChordAction,
  liveControls,
  liveStatusLine,
  type LiveButton,
  type LivePending,
} from '../liveSession'
import {
  actsOn,
  advanceCursor,
  isNaruRole,
  landStamps,
  navigateTarget,
  pendingTurns,
  releaseForReplay,
  sidebarsIntent,
  spokenText,
  transcriptFor,
  turnGroups,
  turnLabel,
} from '../liveTurns'
import { replayControl } from '../liveReplay'
import {
  clampLiveSidebarWidth,
  clearLiveSidebarWidth,
  loadLiveSidebarWidth,
  saveLiveSidebarWidth,
} from '../liveSidebarWidth'
import {
  clampLiveBoardWidth,
  clearLiveBoardWidth,
  loadLiveBoardWidth,
  saveLiveBoardWidth,
} from '../liveBoardWidth'
import {
  DEFAULT_LIVE_LAYOUT_RATIO,
  dividerToRatio,
  loadLiveLayout,
  saveBoardHidden,
  saveChatHidden,
  saveLiveArrangement,
  saveLiveLayoutRatio,
  saveLiveSwapped,
  togglePane,
  visiblePanes,
  type LiveArrangement,
  type LivePane,
} from '../liveLayout'
import { BARGE_IN_VAD, DEFAULT_VAD, initialVad, PRE_ROLL_MS, vadCut, vadStep } from '../liveVad'
import {
  initialWatchdog,
  shouldNoticeAgentEnded,
  noticeInSpan,
  shouldNoticePermission,
  watchdogAfterPoll,
  type Watchdog,
} from '../liveWatchdog'
import { sameBox, windowBox } from '../liveWindow'
import {
  closeVerdict,
  FinalWaits,
  FrameBatcher,
  parseStreamEvent,
  startMessage,
  STOP_MESSAGE,
  STOP_WAIT_MS,
} from '../liveStream'
import { playFailure } from '../speechPlayback'
import { captionActive, captionFraction, captionHeld, captionLength } from '../liveCaption'
import { applyElementSpeed } from '../speechSpeed'
import { getSpeechSpeed, loadSpeechSpeed } from '../speechSpeedStore'
import { playSpeechStream, type SpeechStream } from '../speechStream'
import { decodeOutput, speechRms, tapElement } from '../speechTap'
import { parseTimestamp } from '../time'
import { usePhoneTier } from '../phoneTier'
import type { ConfigLive } from '../types/ConfigLive'
import type { LiveContext } from '../types/LiveContext'
import type { LiveNotice } from '../types/LiveNotice'
import type { LiveState } from '../types/LiveState'
import type { LiveTurn } from '../types/LiveTurn'
import type { LiveWindow } from '../types/LiveWindow'
import type { TranscribeStatus } from '../types/TranscribeStatus'
import { isNearBottom, newSince, ownTurnSince } from '../liveScroll'
import { useFetch } from '../useFetch'
import { GUARD_CHIP_TITLE } from '../voicePeople'
import {
  ambientControl,
  ambientHostPresent,
  AMBIENT_SAY_GRACE_MS,
  ambientRequestStep,
  detectNativeHost,
  installNativeHost,
  needsHostRefresh,
  reportedAmbient,
  reportedAmbientStep,
  stateMessage,
} from '../nativeHost'
import {
  acceptState,
  ambientEdge,
  controlStart,
  controlUrl,
  conversationKey,
  intentFor,
  levelVoiced,
  MIC_FOR_KEY,
  type MicFor,
  micSwitch,
  mutedFromMode,
  parseControlEvent,
  readMicFor,
  reconnectDelay,
  seedMode,
  utteranceClient,
} from '../liveMicControl'

/**
 * Mesa Live, in the header (mesa tasks 855, 857): the whole conversation lives
 * here now, not on a routed page.
 *
 * The person just talks: joining a live conversation opens the microphone on
 * its own (task 917) through page-side audio capture (`liveAudio.ts`,
 * `liveVad.ts`, task 956) — an `AudioWorkletProcessor` hands this component
 * raw blocks, a voice-activity state machine decides where one utterance ends
 * and the next begins, matching the breath the browser's `SpeechRecognition`
 * used to settle a final result on, and each finished segment is posted as a
 * WAV to `POST /api/live/transcribe`, which hands it to the external `auris`
 * binary and answers with text — **where a machine has it installed**. Task
 * 957 makes that an upgrade rather than a dependency: a probe on mount
 * (`transcribeStatus`, beside the config's `listen.engine`) decides between auris and the browser's own
 * `SpeechRecognition` (task 873's original path, restored rather than
 * replaced) as this page's `ListenPath` (`liveRecognition.ts::listenPath`),
 * and only one of the two capture effects below ever runs at a time. That
 * text enters the **existing** held-
 * recording path (`liveRecognition.ts`, task 873) completely unchanged: it
 * **holds** every settled utterance and sends the whole recording as one
 * `user` turn once the person goes quiet — the wait `live.auto-send-ms`
 * names — with the listen switch (the `live-listen` chord or the panel's
 * button, task
 * 887) as an explicit early send; the same press is also what mutes the
 * microphone and keeps it muted for the rest of that session. The capture box
 * in the conversation panel stays as the fallback — a browser with no way to
 * capture audio, or a refused microphone, is the surface as it was: system
 * dictation types into the box once the person has clicked into it, and a line is
 * sent by Enter alone (mesa task 977). Either way this is now the **only**
 * place audio leaves the page: each segment travels once, as one bounded WAV, to that one
 * route, decoded locally by `auris` and never retained (`docs/live.md`). An
 * agent spawned by `Go live` pulls those over the CLI and answers with `mesa live say`,
 * which lands here as a `mesa` turn and is spoken through the same `kokoro-rs`
 * route and the same decoding machinery the inbox's play button uses. A turn
 * may also carry `navigate`, which is how the conversation moves the browser.
 *
 * Four things about the shape of this component are load-bearing:
 *
 * - **The press is the gesture.** A browser weighs an autoplay policy against
 *   the click still on the stack, and every later turn is spoken without one —
 *   so `Go live` is where the `<audio>` element and the `AudioContext` are
 *   unlocked, exactly as the inbox's first press unlocks a read-all run. Until
 *   this browser has had that press, nothing is spoken, nothing navigates and
 *   nothing grabs the keyboard: the conversation may be live on another
 *   device, but this browser has not joined it.
 * - **One player for the app**, never re-keyed, so a turn that starts from a
 *   poll rather than a click still reaches an element a gesture already
 *   unlocked. Apple's media stack refuses this route outright (it is chunked
 *   with no `Content-Length`), so a failure falls back to decoding the WAV
 *   here — `speechStream.ts`, the same path the inbox takes.
 * - **The header is mounted for the life of the app**, which is the whole
 *   reason the conversation lives in it (task 857): `navigate` is the point of
 *   the feature, and a routed page would be unmounted by the navigation it
 *   just performed — cutting its own sentence off mid-word. Since task 887
 *   the panel it renders is a right-hand sidebar rather than a popup — a
 *   portal into App's slot, a sibling of the agents sidebar — but the
 *   component itself has not moved, and neither has the reason. The panel
 *   opens and closes without touching the session; only `End` ends it.
 * - **Pause is this browser's own** (task 882). Stepping out stops the run
 *   whole — no speech, no `navigate`, no sidebar fold — and shuts the
 *   microphone, while the session stays `live` and the agent keeps working;
 *   the turns pile up in the transcript and Resume performs them in order,
 *   starting with the sentence the pause cut off, from its beginning (mesa
 *   task 1161).
 *   No route, no session state: pausing a conversation is not the same event
 *   as ending one, and only one of the two is recoverable.
 * - **The capture box never takes the keyboard on its own** (mesa task 1439,
 *   `liveCapture.ts`): it has focus only when the person clicks or Tabs into
 *   it, so the whiteboard's text can be selected and copied. Dictation does
 *   not need it focused — a transcribed or recognized sentence reaches the
 *   conversation with the keyboard anywhere. The typed box is sent by Enter
 *   alone (mesa task 977) — only a *transcribed* recording is sent on mesa's
 *   own clock.
 *
 * The two page verbs — `navigate` and the sidebar pair (task 859) — are both
 * performed here, in transcript order, when the run *reaches* the turn: the
 * browser moves and the panels fold where the sentence around them said they
 * would. The hub owns neither sidebar's state (App does, for both of them and
 * for the phone tab bar), so collapsing is one call back up.
 */
/**
 * The Mesa Live mark (mesa task 872), drawn rather than typed: the toggle used
 * to carry a 💬 emoji, which rendered in whatever emoji font the platform
 * picked — its own colour, its own weight, its own size, none of them the
 * button's. This is the same vocabulary as the brand mark and the inbox's
 * transport glyphs: one flat sharp-cornered polygon in `currentColor`, so it
 * takes the toggle's cyan-when-open and its hover state for free.
 *
 * The shape is a speech container built as the brand mark's ziggurat — a
 * narrower tier standing on a wider one — with a sharp tail dropped from the
 * base: a mesa that talks. One step rather than the brand mark's three,
 * because the stepping has to survive as *silhouette* at the ~14px this
 * renders at, and three tiers there stop reading as a plateau and start
 * reading as a lump.
 */
function LiveMark() {
  return (
    <svg
      className="live-mark"
      viewBox="0 0 16 16"
      fill="currentColor"
      aria-hidden="true"
      focusable="false"
    >
      <polygon points="1,12 1,7 3,7 3,2 13,2 13,7 15,7 15,12 5,12 2,15 2,12" />
    </svg>
  )
}

/**
 * The whiteboard, as a silhouette: a board on an easel. Deliberately not a
 * variant of `LiveMark` — the two sit side by side in the header, so what
 * separates them has to be the outline, not a detail inside it.
 */
function BoardMark() {
  return (
    <svg
      className="live-mark"
      viewBox="0 0 16 16"
      fill="currentColor"
      aria-hidden="true"
      focusable="false"
    >
      <rect x="1" y="2" width="14" height="9" rx="1" />
      <polygon points="7,11 9,11 11,15 9,15 8,13 7,15 5,15" />
    </svg>
  )
}

function AmbientMark() {
  return (
    <svg
      className="live-icon-mark"
      viewBox="0 0 24 24"
      width="15"
      height="15"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M7 9a5 5 0 1 1 9 3c-1 1.5-2 2-2 4a3 3 0 0 1-5.5 1.5M12 9a1.5 1.5 0 0 1 2 1.5" />
    </svg>
  )
}

function LiveWaveMark() {
  return (
    <svg
      className="live-icon-mark"
      viewBox="0 0 24 24"
      width="15"
      height="15"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M4 10v4M8 6v12M12 3v18M16 7v10M20 10v4" />
    </svg>
  )
}

/**
 * The head's presses, as glyphs (mesa task 1069; the voice switch, 1327).
 *
 * Mute, Pause, End and Close are 44px squares in a strip that also holds a 44px
 * mark and no title, and four words there would be a paragraph. They are
 * drawn rather than lettered for `LiveMark`'s reason: one stroked path in
 * `currentColor` takes the button's amber/red/muted and its hover for free,
 * and each has a real `aria-label`, so nothing is lost to the reader who
 * cannot see the shape.
 */
function PauseMark() {
  return (
    <svg
      className="live-icon-mark"
      viewBox="0 0 24 24"
      width="15"
      height="15"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M9 5v14M15 5v14" />
    </svg>
  )
}

function ResumeMark() {
  return (
    <svg
      // Filled rather than stroked: a stroked triangle at 15px reads as an
      // outline nobody recognises.
      className="live-icon-mark live-icon-solid"
      viewBox="0 0 24 24"
      width="15"
      height="15"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M8 5l11 7-11 7z" />
    </svg>
  )
}

/** Naru's voice: a speaker with sound waves, or struck through when muted. */
function SpeakerMark({ muted }: { muted: boolean }) {
  return (
    <svg
      className="live-icon-mark"
      viewBox="0 0 24 24"
      width="15"
      height="15"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M4 9v6h4l5 4V5L8 9H4z" />
      <path d={muted ? 'M16 9l5 6M21 9l-5 6' : 'M16 9a4 4 0 0 1 0 6M18.5 6.5a7.5 7.5 0 0 1 0 11'} />
    </svg>
  )
}

/** Ending is a power symbol rather than a square stop: the conversation is a
 *  thing that was switched on, and the agent behind it is switched off with
 *  it. */
function EndMark() {
  return (
    <svg
      className="live-icon-mark"
      viewBox="0 0 24 24"
      width="15"
      height="15"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M12 3v9M6.5 6.5a8 8 0 1 0 11 0" />
    </svg>
  )
}

/** Detaching is an unplugged cord: this browser steps out, the agent stays. */
function DetachMark() {
  return (
    <svg
      className="live-icon-mark"
      viewBox="0 0 24 24"
      width="15"
      height="15"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M9 3v5M15 3v5M6 8h12v3a6 6 0 0 1-12 0V8zM12 17v4" />
    </svg>
  )
}

function CloseMark() {
  return (
    <svg
      className="live-icon-mark"
      viewBox="0 0 24 24"
      width="14"
      height="14"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M6 6l12 12M18 6L6 18" />
    </svg>
  )
}

/** The listen switch's own glyph: a microphone on its stand. */
function MicMark() {
  return (
    <svg
      className="live-icon-mark"
      viewBox="0 0 24 24"
      width="19"
      height="19"
      aria-hidden="true"
      focusable="false"
    >
      <rect x="9" y="3" width="6" height="11" rx="3" />
      <path d="M5 11a7 7 0 0 0 14 0M12 18v3" />
    </svg>
  )
}

/** The replay button's transport glyphs (mesa task 1449) — the same drawn
 *  vocabulary the inbox's play button uses (`InboxView.tsx`'s `TransportIcon`
 *  family), redrawn here rather than exported: each panel draws its own
 *  icons rather than importing another's. */
function ReplayIcon({ children }: { children: React.ReactNode }) {
  return (
    <svg
      className="transport-icon"
      viewBox="0 0 16 16"
      fill="currentColor"
      aria-hidden="true"
      focusable="false"
    >
      {children}
    </svg>
  )
}

const ReplayPlayIcon = () => (
  <ReplayIcon>
    <polygon points="4,2 14,8 4,14" />
  </ReplayIcon>
)

const ReplayStopIcon = () => (
  <ReplayIcon>
    <rect x="3" y="3" width="10" height="10" />
  </ReplayIcon>
)

/** Synthesising: nothing is sounding yet, so there is no transport to draw. */
const ReplayPendingIcon = () => (
  <ReplayIcon>
    <rect x="1" y="7" width="3" height="3" />
    <rect x="6.5" y="7" width="3" height="3" />
    <rect x="12" y="7" width="3" height="3" />
  </ReplayIcon>
)

/** The toolbar's show/hide-chat glyph (mesa task 1483): a speech bubble. */
/** The composer's microphone-source glyph (mesa task 1565): three sliders. */
function SlidersMark() {
  return (
    <svg
      className="live-icon-mark"
      viewBox="0 0 24 24"
      width="16"
      height="16"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M4 21v-7M4 10V3M12 21v-9M12 8V3M20 21v-5M20 12V3M1 14h6M9 8h6M17 16h6" />
    </svg>
  )
}

/** The composer's send glyph (mesa task 1565): an arrow. */
function SendMark() {
  return (
    <svg
      className="live-icon-mark"
      viewBox="0 0 24 24"
      width="16"
      height="16"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M5 12h14M13 6l6 6-6 6" />
    </svg>
  )
}

function ChatMark() {
  return (
    <svg
      className="live-icon-mark"
      viewBox="0 0 24 24"
      width="15"
      height="15"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M4 5h16v11H9l-5 4z" />
    </svg>
  )
}

/** The toolbar's swap glyph: two arrows passing each other. */
function SwapMark() {
  return (
    <svg
      className="live-icon-mark"
      viewBox="0 0 24 24"
      width="15"
      height="15"
      aria-hidden="true"
      focusable="false"
    >
      <path d="M4 8h15M15 4l4 4-4 4M20 16H5M9 12l-4 4 4 4" />
    </svg>
  )
}

/** The arrangement toggle's glyph (mesa task 1447): two rectangles, stacked or
 *  side by side depending which way the button is about to switch to. */
function ArrangeMark({ side }: { side: boolean }) {
  return (
    <svg
      className="live-icon-mark"
      viewBox="0 0 24 24"
      width="15"
      height="15"
      aria-hidden="true"
      focusable="false"
    >
      {side ? (
        <>
          <rect x="3" y="4" width="8" height="16" rx="1" />
          <rect x="13" y="4" width="8" height="16" rx="1" />
        </>
      ) : (
        <>
          <rect x="4" y="3" width="16" height="8" rx="1" />
          <rect x="4" y="13" width="16" height="8" rx="1" />
        </>
      )}
    </svg>
  )
}

/**
 * How long this conversation has been going, ticking once a second.
 *
 * Its own component so that clock is not `LiveHub`'s: the hub is a large tree
 * that re-renders on every poll already, and a second timer driving it would
 * be the most expensive thing on the page for the least reason.
 */
function LiveElapsed({ startedAt }: { startedAt: string }) {
  const [now, setNow] = useState(() => Date.now())
  useEffect(() => {
    const timer = window.setInterval(() => setNow(Date.now()), 1000)
    return () => window.clearInterval(timer)
  }, [])
  return <>{elapsedLabel(parseTimestamp(startedAt).getTime(), now)}</>
}

/**
 * How long a route/context change settles before it is reported. Ambient
 * telemetry, so the wait costs nothing the person can feel; long enough that a
 * caret walking down a file or a tab being flicked through is one report
 * rather than a dozen.
 */
const REPORT_DEBOUNCE_MS = 300

/**
 * How often the conversation is refetched — and, while one is live, how often
 * the window box is sampled. One number for both: a sample is only a read of
 * four properties the browser already has, and pairing it with the poll keeps
 * the hub's ambient cadence a single thing rather than two that drift.
 */
const POLL_MS = 2000

/**
 * The tail of the page's one queue of utterance posts (mesa task 1353). Each
 * step starts only once the one before it has settled, so a post awaiting the
 * ink's flatten can neither be overtaken nor share its ink with the next.
 * Module-level rather than a ref: there is one `LiveHub` for the life of the
 * page, and the React Compiler lint refuses a ref written from `post` (it
 * reports the whole component once one is).
 */
let postTail: Promise<void> = Promise.resolve()
function enqueuePost(step: () => Promise<void>): Promise<void> {
  const next = postTail.then(step)
  postTail = next.catch(() => undefined)
  return next
}

/**
 * What one server capture run has open. Filled in step by step by
 * `openPcmCapture`, so a cleanup that runs while it is still opening closes
 * exactly what exists.
 */
interface PcmCapture {
  stream: MediaStream | null
  ctx: AudioContext | null
  node: AudioWorkletNode | null
  source: MediaStreamAudioSourceNode | null
  blobUrl: string | null
}

function emptyCapture(): PcmCapture {
  return { stream: null, ctx: null, node: null, source: null, blobUrl: null }
}

/**
 * Opens the stream, the context and the worklet, in that order — each
 * awaited step bails if the conversation stopped wanting the microphone
 * while it was opening, closing whatever this call already has. `true` once
 * `onFrame` is wired; shared by both server capture paths (the POST path and
 * the streaming path, mesa task 1395).
 */
async function openPcmCapture(
  cap: PcmCapture,
  constraint: MediaTrackConstraints | boolean,
  running: () => boolean,
  onFrame: (samples: Float32Array) => void,
): Promise<boolean> {
  const stream = await navigator.mediaDevices.getUserMedia({
    audio: constraint,
  })
  cap.stream = stream
  if (!running()) {
    stream.getTracks().forEach((t) => t.stop())
    cap.stream = null
    return false
  }
  let ctx: AudioContext
  try {
    ctx = new AudioContext({ sampleRate: TARGET_SAMPLE_RATE })
  } catch {
    // A browser that refuses the rate still works: each path is handed
    // `ctx.sampleRate` and downsamples in the page instead.
    ctx = new AudioContext()
  }
  cap.ctx = ctx
  // The press that joined the conversation is the gesture that permits
  // this — the same one `act()` already spends on the player and the
  // clock.
  await ctx.resume()
  if (!running()) {
    void ctx.close()
    cap.ctx = null
    stream.getTracks().forEach((t) => t.stop())
    cap.stream = null
    return false
  }
  const blobUrl = URL.createObjectURL(new Blob([PCM_WORKLET_SOURCE], { type: 'text/javascript' }))
  cap.blobUrl = blobUrl
  await ctx.audioWorklet.addModule(blobUrl)
  if (!running()) return false
  const node = new AudioWorkletNode(ctx, 'mesa-pcm')
  cap.node = node
  const source = ctx.createMediaStreamSource(stream)
  cap.source = source
  // Deliberately not connected onward to `ctx.destination` — that would
  // play the person's own microphone back at them.
  source.connect(node)
  // The Mic panel's gain (naru task 3078) scales every block before anything
  // reads it, read per block so a slider move applies at once.
  node.port.onmessage = (e) => onFrame(applyGain(e.data as Float32Array, readGainPct()))
  return true
}

/**
 * What the dock (mesa task 1567, `docs/dock.md`) lends the hub in place of the
 * right-hand sidebar: whether its two panels are showing, and the verbs to
 * show or hide them. Absent on the phone tier, which keeps the one aside.
 */
export type LiveDock = {
  chatVisible: boolean
  boardVisible: boolean
  /** The nav's orb is on screen (an expanded nav), so only then does it render. */
  orbPanelShown: boolean
  reveal: (panel: 'chat' | 'board' | 'main') => void
  hide: (panel: 'chat' | 'board') => void
  /** Unsent ink pins the board: the dock must not move or close it. */
  setBoardFrozen: (frozen: boolean) => void
}

export function LiveHub({
  onSidebars,
  slot,
  dock = null,
  navCollapsed,
  agentsCollapsed,
  activeProjectId,
}: {
  /** Fold both sidebars away (`true`) or bring them back. App owns that state
   *  — the hub only relays what the conversation asked for. */
  onSidebars: (collapsed: boolean) => void
  /** Where the conversation panel is rendered (mesa task 887): the shell's
   *  right-hand sidebar slot, `null` until App's own ref has landed. */
  slot: HTMLElement | null
  /** Docked (mesa task 1567): the panels live in the dock, not in `slot`. */
  dock?: LiveDock | null
  /** App's two sidebar flags and the project the route is on, read only
   *  into the view line each turn carries (mesa task 1424, `liveView.ts`). */
  navCollapsed: boolean
  agentsCollapsed: boolean
  activeProjectId: number | null
}) {
  // Learn the speech speed up front, so the first item is already at it.
  useEffect(loadSpeechSpeed, [])
  // What the listen switch is bound to (mesa task 1079). The keymap is the
  // page-wide one; the label is what the button's title and the capture hint
  // say, so a rebound chord is named wherever the shipped one used to be.
  const keymap = useKeymap()
  const listenChordLabel = chordLabel(keymap['live-listen'][0] ?? LISTEN_CHORD)

  // The exclusive id cursor the poll asks from. A ref, not state: it is read
  // inside `load` on every tick and rendered nowhere, so advancing it must not
  // cost a render.
  const cursor = useRef<number | null>(null)
  const { data, error, refetch } = useFetch(
    () => getLive(cursor.current ?? undefined),
    'live',
    { pollMs: POLL_MS },
  )
  const session = data?.session ?? null
  const agentEnded = data?.agent_ended ?? null
  // This Naru's live voice guard switch (naru task 2666), for the head's
  // indicator; Settings > Voice flips it, so it is polled, slowly, and only
  // while a conversation is on (the only time the chip shows).
  const voiceGuard = useFetch(() => getVoiceGuard(), 'voice-guard', {
    pollMs: session !== null ? 15_000 : undefined,
  })
  // The poll coming back after failing is the server restarting — maybe at a
  // new build, so have `App` re-read `/api/version` (naru task 2656).
  const pollFailed = useRef(false)
  useEffect(() => {
    if (error !== null) pollFailed.current = true
    else if (pollFailed.current) {
      pollFailed.current = false
      requestBuildCheck()
    }
  }, [error])
  const live = isLive(session)
  const offer = data?.offer ?? null
  // The native host, decided once (see below where it matters most). The
  // ambient "can help" offer is the Mac app's: a plain browser never glows.
  const [native] = useState(() => detectNativeHost(window as unknown as Record<string, unknown>))
  // naru-audio owns the microphone's mute (naru tasks 2179, 2181,
  // `liveMicControl.ts`) in a plain browser and under a host alike, and the
  // page is a control client of it.
  // The control socket is open *and* has delivered a
  // `state`. Until then the mic switch is disabled and capture stays shut —
  // there is no optimistic value.
  const [micReady, setMicReady] = useState(false)
  // Ambient mode (naru task 1746): a native host keeps the live session open
  // while this page's run is paused. The host's push is authoritative; the
  // ref is what the receiver reads, and the flag only means anything while
  // the session is live.
  const [ambientState, setAmbientState] = useState(false)
  const ambientRef = useRef(false)
  // An ambient offer-accept is in flight (a second press must not post twice).
  const acceptingOffer = useRef(false)
  const setAmbientNow = useCallback((next: boolean) => {
    ambientRef.current = next
    setAmbientState(next)
  }, [])
  const ambient = ambientState && live
  // An ambient host is the native shell or, in a plain browser, the audio
  // server checking in (naru task 2374): the session's `ambient` is non-null
  // only while a host has reported within 10 s.
  const reportedHostAmbient = session?.ambient ?? null
  // The nav's "Listening" badge follows this poll rather than polling itself.
  const hostAmbientOn = session?.ambient === true
  useEffect(() => {
    setLiveAmbient(hostAmbientOn)
    return () => setLiveAmbient(false)
  }, [hostAmbientOn])
  const hostPresent = ambientHostPresent(native !== null, reportedHostAmbient)
  const glowing = hostPresent && offerGlows(offer, live, ambient)

  // The live section of `~/.mesa/config.json`, for the one value this page
  // reads out of it: how long the person may fall silent before a
  // transcribed recording is sent (mesa task 886; the typed box itself sends
  // on Enter alone as of mesa task 977). Asked once per conversation joined
  // rather than on mount — the hub is mounted for the life of the app, so
  // reading it at start is what makes an edit in Settings land on the next
  // conversation without a reload.
  // `null` until it answers, and left `null` if it never does: the built-in
  // wait applies then (`autoSendIdleMs`), because a settings file must never
  // be what stalls a conversation.
  const [liveConfig, setLiveConfig] = useState<ConfigLive | null>(null)
  useEffect(() => {
    if (!live) return
    let dropped = false
    getLiveConfig().then(
      (config) => {
        if (!dropped) setLiveConfig(config)
      },
      () => {},
    )
    return () => {
      dropped = true
    }
  }, [live])
  const autoSendMs = autoSendIdleMs(liveConfig)
  const graceMs = fragmentGraceMs(liveConfig)

  // The correction table for mishearings of mesa's own vocabulary (mesa task
  // 922) — built once per conversation, keyed on the session id, rather than rebuilt on every recognised result:
  // the set of names worth correcting *to* does not change mid-conversation.
  // Held in a ref, not state, since it is read from inside `onresult`
  // (a media-event handler set up once per recognizer, long after the render
  // that built it) rather than rendered. Seeded with mesa's own names so a
  // conversation is never briefly running with none; `listProjects` folds in
  // whatever this install's projects are named. A failed fetch is a nicety
  // lost, not a conversation broken — the ref just keeps the built-in set.
  const vocabRef = useRef<Vocabulary>(buildVocabulary(MESA_VOCABULARY))
  const vocabBuiltFor = useRef<number | null>(null)
  // Every project's name by id, off the same fetch, for the view line's
  // project part (mesa task 1424) — the route's project, not the session's.
  const projectNames = useRef<Map<number, string>>(new Map())
  useEffect(() => {
    const id = session?.id ?? null
    if (id === null || vocabBuiltFor.current === id) return
    vocabBuiltFor.current = id
    listProjects()
      .then((projects) => {
        vocabRef.current = buildVocabulary([
          ...MESA_VOCABULARY,
          ...projects.map((p) => p.name),
        ])
        projectNames.current = new Map(projects.map((p) => [p.id, p.name]))
      })
      .catch(() => {
        vocabRef.current = buildVocabulary(MESA_VOCABULARY)
      })
  }, [session?.id])

  // The transcript, accumulated: each poll answers only with what is new, so
  // this component holds the conversation and the server holds the tail.
  const [turns, setTurns] = useState<LiveTurn[]>([])
  const [pending, setPending] = useState<LivePending>(null)
  // The last failed call, or a synthesiser that refused — the status line's
  // top rank, since a panel that says "listening" after a failure is lying.
  const [actionError, setActionError] = useState<string | null>(null)
  const [speaking, setSpeaking] = useState(false)
  // Live captions (mesa task 1555): the turn the player took in hand to speak,
  // and how many characters of it the voice has reached. Cleared wherever the
  // player is released, so everything that is not a turn being spoken shows
  // its whole text (`liveCaption.ts::captionActive`).
  const [captionId, setCaptionId] = useState<number | null>(null)
  const [captionChars, setCaptionChars] = useState(0)
  // Every turn the player has taken in hand, kept after it ends: `captionId`
  // clears at the end but `played_at` only arrives on the next poll, and a turn
  // just heard must not be held back again in between.
  const [captionedIds, setCaptionedIds] = useState<ReadonlySet<number>>(new Set())
  // Whether this component must decode the audio itself rather than hand the
  // URL to an <audio> element — the same latch, for the same reason, as the
  // inbox's: set only once decoded audio has actually sounded, because a media
  // `error` carries no reason and a missing synthesiser looks identical to a
  // media stack that cannot play the stream.
  const [decodes, setDecodes] = useState(false)
  const [draft, setDraft] = useState('')
  // Auto-send, or draft mode (naru task 2572, `liveDraftMode.ts`): read by
  // `flushRecording` and the cap spill through a ref, since both run outside
  // the render that set it.
  const [autoSend, setAutoSend] = useState(readAutoSend)
  const autoSendRef = useRef(autoSend)
  useEffect(() => {
    autoSendRef.current = autoSend
  }, [autoSend])
  const inputRef = useRef<HTMLTextAreaElement>(null)
  // The box grows with what is in it, up to the CSS max-height, then scrolls.
  useEffect(() => {
    const box = inputRef.current
    if (box === null) return
    box.style.height = 'auto'
    box.style.height = `${box.scrollHeight}px`
  }, [draft])
  // Whether a press on this browser has unlocked audio. Not the same question
  // as "is the conversation live": a session started from `mesa live start`,
  // or a page reloaded mid-conversation, is live with no gesture behind it —
  // which is what the `Listen` control exists for (`liveSession.ts`). State
  // rather than a read of `clock.current`, because it decides what is rendered.
  const [unlocked, setUnlocked] = useState(false)
  // This browser's own id, and the claim on the conversation's voice it backs
  // (mesa task 1267 — `liveSpeaker.ts` for why there is a claim at all).
  // Generated once and kept in `localStorage`, so a page reloaded
  // mid-conversation goes on being the speaker rather than starting an echo
  // with itself. It goes nowhere but the claim and the route report.
  const client = useMemo(() => liveClientId(), [])
  // Claiming is ambient, exactly as the route report is: the press it rides on
  // has already done its own work, and a failure — no live session yet, most
  // often — costs this browser the voice rather than the press.
  const claimVoice = useCallback(() => {
    claimLiveSpeaker(client).catch(() => {})
  }, [client])
  // The conversation panel. Purely visual: closing it calls no route and stops
  // nothing — the session, the audio and the capture box all carry on.
  // The panel's two sections (mesa task 1447, `liveLayout.ts`): stacked or
  // side by side, the divider's own position, which are showing and which
  // comes first (the toolbar's four toggles, mesa task 1483) — read
  // once at mount and written straight through to storage on every change, the
  // same discipline `width` below already keeps.
  const [layout, setLayout] = useState(() => loadLiveLayout())
  const setArrangement = useCallback((arrangement: LiveArrangement) => {
    saveLiveArrangement(arrangement)
    setLayout((l) => ({ ...l, arrangement }))
  }, [])
  const hasBoardsRef = useRef(false)
  const togglePaneShown = useCallback((pane: LivePane) => {
    setLayout((l) => {
      const next = togglePane(l, pane, hasBoardsRef.current)
      saveBoardHidden(next.boardHidden)
      saveChatHidden(next.chatHidden)
      return next
    })
  }, [])
  const [openLocal, setOpenLocal] = useState(false)
  // Docked, "open" is the chat panel being the front tab of a group, and every
  // opener goes through the dock; the ref keeps the stable callbacks below (and
  // the `#/live` listener) on the current dock without re-subscribing.
  const dockRef = useRef(dock)
  useEffect(() => {
    dockRef.current = dock
  }, [dock])
  const showBoard = useCallback(() => {
    if (dockRef.current) {
      dockRef.current.reveal('board')
      return
    }
    saveBoardHidden(false)
    setLayout((l) => ({ ...l, boardHidden: false }))
  }, [])
  const hideBoard = useCallback(() => {
    if (dockRef.current) {
      dockRef.current.hide('board')
      return
    }
    // Through the toggle, not a bare flag: hiding the board while the chat is
    // hidden too must bring the chat back rather than empty the panel.
    setLayout((l) => {
      if (!visiblePanes(l, hasBoardsRef.current).board) return l
      const next = togglePane(l, 'board', hasBoardsRef.current)
      saveBoardHidden(next.boardHidden)
      saveChatHidden(next.chatHidden)
      return next
    })
  }, [])
  const toggleSwapped = useCallback(() => {
    setLayout((l) => {
      saveLiveSwapped(!l.swapped)
      return { ...l, swapped: !l.swapped }
    })
  }, [])
  const open = dock ? dock.chatVisible : openLocal
  const setOpen = useCallback((next: boolean) => {
    const d = dockRef.current
    if (!d) setOpenLocal(next)
    else if (next) d.reveal('chat')
    else d.hide('chat')
  }, [])
  // The arrangement actually on screen right now, as opposed to the one
  // stored (mesa task 1447 fix round, finding 3): the phone tier's own
  // `@media (max-width: 600px)` rule in App.css forces `.live-panel-side`
  // into a column regardless of what `layout.arrangement` says, so any JS
  // that has to agree with the *rendered* axis — the divider drag's math, the
  // frozen-ink floor below — reads this instead of the stored preference
  // directly. `usePhoneTier()` is `phoneTier.ts`'s one `MediaQueryList` for
  // this breakpoint, reused rather than a second query: the rule this must
  // stay in step with is CSS's own, not a new one of its own.
  const phone = usePhoneTier()
  const effectiveArrangement: LiveArrangement = phone ? 'stacked' : layout.arrangement
  // How wide the panel is (mesa task 1144) — two stored widths rather than
  // one, because the panel needs more room once it is also holding a board
  // than while it holds only the conversation. `chatWidth` is
  // `liveSidebarWidth.ts`'s own key, unchanged; `panelWidth` repurposes
  // `liveBoardWidth.ts` — the board's own floating width before this task —
  // to the same panel while its board section is showing. `null` is "no
  // opinion" for either: the aside then sets no inline `--live-sidebar-width`
  // at all and App.css's per-state `min()` stands. Desktop tiers only: the
  // phone tier's drawer sets its width directly.
  const [chatWidth, setChatWidth] = useState<number | null>(() => loadLiveSidebarWidth())
  const [panelWidth, setPanelWidth] = useState<number | null>(() => loadLiveBoardWidth())
  const [resizing, setResizing] = useState(false)
  const asideRef = useRef<HTMLElement | null>(null)
  // The width the drag has reached, so `mouseup` can store it without the
  // effect having to re-subscribe on every frame of the drag. One ref per
  // stored width, since a drag started while the board section is showing
  // must never overwrite the chat-only width and vice versa.
  const chatWidthRef = useRef(chatWidth)
  const panelWidthRef = useRef(panelWidth)
  // The person stepped out of the conversation without ending it (mesa task
  // 882): this browser speaks nothing, hears nothing and is driven nowhere
  // until Resume. Deliberately *this browser's* state and nothing more — no
  // route, no column, no effect on the session or the agent, which both carry
  // on. The ref beside it is what `run()`, the recognizer's lifecycle and the
  // auto-send deadline read, since all three run outside the render that
  // changed it; every write goes through `setPausedNow` so the two can never
  // disagree by a render.
  const [paused, setPaused] = useState(false)
  const pausedRef = useRef(false)
  const setPausedNow = useCallback((next: boolean) => {
    pausedRef.current = next
    setPaused(next)
  }, [])
  // The person's own switch on Naru's *voice* (mesa task 1327) — distinct
  // from `muted` below, which is the microphone. While it is on this page
  // says nothing: every turn it would have spoken is read instead
  // (`liveSpeaker.ts::spokenTurnVerdict`), taken in hand and stamped
  // `played_at`, while actions are still performed in order and the
  // microphone and the typed box carry on. Browser-side and this browser's
  // alone, like pause — no route, no claim change — and the ref is what
  // `run()` reads, since it advances from media events.
  const [speechMuted, setSpeechMuted] = useState(false)
  const speechMutedRef = useRef(false)
  const setSpeechMutedNow = useCallback((next: boolean) => {
    speechMutedRef.current = next
    setSpeechMuted(next)
  }, [])
  // The person's own switch on the microphone (mesa task 887). Still
  // *initialises* muted — a page with no conversation joined is not listening
  // to the room — but joining one opens it on its own (the control socket's
  // `start` below, mesa task 917): a hands-free surface that waits for a press before it can
  // hear is not hands-free. A press — the keystroke (`live-listen`) or the
  // button in the conversation panel — is what turns it back off, and keeps
  // it off for the rest of that session. Browser-side and this browser's
  // alone, like pause: no route, no session state, and mesa carries on
  // speaking while it is off. The ref is what the recognizer's own handlers
  // read, since they fire long after the render that changed it — the same
  // pairing as `pausedRef`. Since naru task 2179 the mute is naru-audio's
  // (`liveMicControl.ts`): the only writer is the control socket's effect
  // below `toggleListening`, and the press sends an intent.
  const [muted, setMuted] = useState(true)
  const mutedRef = useRef(true)
  const setMutedNow = useCallback((next: boolean) => {
    mutedRef.current = next
    setMuted(next)
  }, [])
  // The native host (mesa task 1628, `nativeHost.ts`): a WKWebView app that
  // owns the microphone. Decided once; `null` in every plain browser, where
  // every branch below on it is skipped and nothing changes. When present the
  // page opens no `getUserMedia` anywhere and `muted` is what the host reports.
  // The engine still guessing. Shown, and sent only as the tail of a flush
  // (`liveRecognition.ts`). The ref is what the listen switch reads: it flips
  // from a press, outside the render that last set this.
  const [interim, setInterim] = useState('')
  const interimRef = useRef('')
  const setInterimNow = useCallback((next: string) => {
    interimRef.current = next
    setInterim(next)
  }, [])
  // What the microphone has heard since the person turned it on (mesa task
  // 889) — settled sentences only, joined in the order they were said, and
  // held here until the switch goes off. Shown above the box, so a recording
  // is never something happening out of sight. The ref is read from the
  // recognizer's handlers and from the press that ends it, both of which run
  // outside the render that last changed it.
  const [recording, setRecording] = useState('')
  const recordingRef = useRef('')
  const setRecordingNow = useCallback((next: string) => {
    recordingRef.current = next
    setRecording(next)
  }, [])
  // When the person was last heard — interim results included (mesa task
  // 917): the silence timer below has to restart on a mid-sentence pause the
  // person fills back in, not only on a settled sentence. A ref because the
  // timer reads it long after the render that bumped it; the tick is what
  // gets the effect that owns the timer to re-run and restart the wait.
  // `at` is for the auris path (mesa task 1189), which learns the person was
  // talking only when a segment comes back as words and backdates the stamp
  // to that segment's last loud frame; the browser path stamps "now".
  const heardAt = useRef(0)
  const [heardTick, setHeardTick] = useState(0)
  const markHeard = useCallback((at: number = Date.now()) => {
    heardAt.current = at
    setHeardTick((t) => t + 1)
  }, [])
  // Whether the VAD has an utterance open right now (mesa task 1189) — the
  // auris path's other "not yet known" beside `hearing`: the silence clock no
  // longer moves on audible frames, so while a segment is still being spoken
  // it may read as stale, and the flush waits for the segment instead.
  // Written only on the open/close edges, never per frame. The ref is what
  // the silence timer reads when it fires; the state is the settle edge.
  const [segmentOpen, setSegmentOpen] = useState(false)
  const segmentOpenRef = useRef(false)
  const setSegmentOpenNow = useCallback((next: boolean) => {
    segmentOpenRef.current = next
    setSegmentOpen(next)
  }, [])
  // The microphone was refused — by the person or by the browser's policy.
  // Terminal for this page: retrying would reopen the permission prompt for
  // ever, and the typed box is exactly the surface to fall back to.
  const [blocked, setBlocked] = useState(false)
  // Three capabilities feed one `ListenPath` (mesa task 957,
  // `liveRecognition.ts::listenPath`): whether this browser can open
  // page-side capture at all (`capturesAudio`, mesa task 956), whether it has
  // a `SpeechRecognition` of its own, and whether the server has an `auris`
  // that answered. The first two are properties of the browser and never
  // change under a loaded page, so each is asked once; the third is a network
  // round trip and starts `null` — "mesa has not asked yet" — rather than a
  // guess, because guessing wrong in either direction is a real cost: assuming
  // auris and finding out otherwise would open no microphone at all for the
  // seconds the guess was wrong, and assuming no auris would start the
  // browser recognizer (opening the wrong microphone) only to tear it down a
  // beat later once the real answer landed. `transcribes` therefore gates
  // both capture effects below directly, never just `path`.
  const [captures] = useState(
    () => capturesAudio(window as unknown as Record<string, unknown>),
  )
  const [hasRecognizer] = useState(
    () => recognitionCtor(window as unknown as Record<string, unknown>) !== null,
  )
  const [transcribes, setTranscribes] = useState<boolean | null>(null)
  // The rest of the probe's answer (mesa task 1390): which engine the server
  // runs and, when it is not ready, the sentence to show — plus the config's
  // `listen.engine`, the person's deliberate opt-in to the browser recognizer.
  // Either request failing reads as `legacy`/`server`, today's behaviour.
  const [audio, setAudio] = useState<TranscribeStatus | null>(null)
  const [listenEngine, setListenEngine] = useState<string | null>(null)
  // `listen.model`, named in the streaming path's `start` (mesa task 1395)
  // exactly as the one-shot route names it to the daemon.
  const [listenModel, setListenModel] = useState<string | null>(null)
  // `listen.vocabulary`, named as the live socket's `hotwords` (naru task
  // 2385): the live passthrough adds none, as the dictation route did.
  const [listenVocabulary, setListenVocabulary] = useState<string | null>(null)
  const applyProbe = useCallback((status: TranscribeStatus | null) => {
    setAudio(status)
    setTranscribes(status?.available === true)
  }, [])
  useEffect(() => {
    let dropped = false
    // Both answers land together, so `transcribes` leaves `null` — the gate
    // both capture effects wait on — only once `path` is final.
    Promise.all([
      transcribeStatus().catch(() => null),
      getListen().catch(() => null),
    ]).then(([status, listen]) => {
      if (dropped) return
      setListenEngine(listen?.engine ?? null)
      setListenModel(listen?.model ?? null)
      setListenVocabulary(listen?.vocabulary ?? null)
      applyProbe(status)
    })
    return () => {
      dropped = true
    }
  }, [applyProbe])
  // The banner's Retry: ask the server for a fresh probe rather than its
  // cached answer (mesa task 1408) and let `path` follow the answer — a
  // daemon started since flips this page onto the server path.
  const [retrying, setRetrying] = useState(false)
  const retryProbe = useCallback(() => {
    setRetrying(true)
    // A failed Retry keeps the previous answer: only the first load reads a
    // failure as legacy, and a naru-audio page must never fall back to the
    // browser recognizer because one retry could not reach the server.
    transcribeStatus(true)
      .then(applyProbe, () => {})
      .finally(() => setRetrying(false))
  }, [applyProbe])
  // Whether this browser can be the way in at all, and through which engine.
  // `recognizesSpeech`, `captureHint` and `offersInputChoice` all still read
  // `supported` for exactly the question it has always answered — "is the
  // microphone the way in on this browser" — regardless of which path
  // answers yes; only `captureHint` and the two capture effects need to know
  // *which*.
  //
  // `path` is deliberately computed from what is *known* — `transcribes ===
  // true` — rather than from `transcribes` itself, so a probe still in flight
  // reads exactly like "asked, and there is no auris" rather than like
  // "neither way in exists". Those are not the same claim, but until the
  // probe answers mesa cannot tell them apart, and `captureHint`'s ladder
  // puts `'none'` *above* `!live` — so treating the gap as `'none'` would
  // paint "Neither auris nor this browser can listen here" on every cold
  // load, in every browser, before self-correcting a moment later. That is
  // exactly the failure this module's own `captureHint` doc warns against: a
  // line that answers the question wrong on a several-second cycle. Reading
  // the gap as `false` instead means a browser with no recognizer of its own
  // just answers `'none'` truthfully throughout (this machine's permanent
  // state, whether or not auris later turns out to be there), a browser with
  // a recognizer paints `'browser'` immediately and only flips to `'auris'`
  // once the probe confirms it — a label change on the *listening* line,
  // which needs live + joined + a press, none of which fits inside the probe
  // window — and only Firefox-with-auris (no recognizer, so nothing to fall
  // back to until the probe lands) sees a residual flash, on the rarest
  // combination and the one where "neither can listen" was true a moment
  // before.
  //
  // The two capture effects below do NOT get to make this approximation:
  // they gate on `transcribes !== null` — the probe having actually
  // *answered* — because opening the wrong engine for the probe's one fetch
  // and tearing it down a beat later is a real cost (a flashed permission
  // prompt, a microphone opened and closed) that a render label is not.
  // A native host captures for the page, so the page is always capable of
  // listening and the hints and controls read as the `auris` path would.
  const path: ListenPath =
    native !== null
      ? 'auris'
      : listenPath({
          transcribes: transcribes === true,
          captures,
          recognizes: hasRecognizer,
          audioEngine: audio?.engine ?? null,
          listenEngine,
        })
  // `'unavailable'` keeps the microphone shut exactly as `'none'` does; the
  // banner below is what tells the two apart.
  const supported = path !== 'none' && path !== 'unavailable'
  const banner = path === 'unavailable' ? unavailableBanner(audio?.message ?? null) : null
  // Whether this browser's `SpeechRecognition` accepts a `MediaStreamTrack`
  // argument to `start()` — discoverable only by trying it (Safari, and
  // Chromium before 135, throw a `TypeError`). Irrelevant to the auris path,
  // which opens `getUserMedia` itself and understands a `deviceId` constraint
  // universally; read only where `path === 'browser'` chooses to route a
  // device through the engine instead.
  const [routes, setRoutes] = useState(true)
  // Which microphone to listen through (mesa task 884, `liveDevices.ts`), and
  // what there is to choose from. The list is the browser's, re-read whenever
  // it changes; the choice is this machine's, remembered across visits.
  const [inputs, setInputs] = useState<AudioInput[]>([])
  const [storedInput, setStoredInput] = useState(readInputChoice)
  // A device that is here, is chosen, and will not open — another application
  // holding the input is the everyday case, and unlike an unplugged one it
  // never leaves `inputs`, so nothing else would stop mesa asking it again on
  // every turn for the rest of the conversation. Latched per device rather
  // than for the page: picking a different one is a fresh question, and so is
  // picking this one again after quitting whatever was holding it.
  const [refusedInput, setRefusedInput] = useState<string | null>(null)
  // The current input level, 0..1, for the meter beside the listen switch —
  // what replaced `interimResults` as the sign the microphone is doing
  // anything at all. A microphone with no visible response looks broken, and
  // a level is the cheap honest answer where a partial transcript would need
  // a streaming decoder mesa does not have (mesa task 956).
  const [level, setLevel] = useState(0)
  // How many segments are queued for or in flight to the transcribe route
  // right now — almost always 0 or 1, since segments are posted in order, but
  // never assumed to be: it is a count, not a flag, so a slow request does not
  // read as "stopped hearing" for the length of it. Written by `chainRef`
  // below (mesa task 1154), so it is exactly the chain's own count and stays
  // above zero for the whole of a mic-off drain.
  const [hearing, setHearing] = useState(0)
  // When the person was last audibly talking, or `null` while the microphone
  // is shut. Written from the same place `level` is, and read only through
  // `showsHearing` — the hold it feeds is what keeps the status pill and the
  // header mark steady across a sentence instead of blinking once per
  // segment (mesa task 1073).
  const [voicedAt, setVoicedAt] = useState<number | null>(null)
  // What actually drops the pill when the person goes quiet. `showsHearing`
  // is still the rule — this only guarantees a render at the moment its hold
  // clause goes false, because nothing else will: `setLevel` bails out on an
  // unchanged value, so a stream of digital silence (muted hardware, or a
  // synthetic all-zero buffer) renders nothing at all and the pill would
  // stay latched open, the same bug we are fixing turned the other way
  // round. It re-arms on every newer stamp, which is cheap now the stamp
  // rides the meter's throttle, and the `at === voicedAt` guard means a
  // stamp that landed after this timer was set is never the one it clears.
  useEffect(() => {
    if (voicedAt === null) return
    const timer = setTimeout(
      () => setVoicedAt((at) => (at === voicedAt ? null : at)),
      HEARING_HOLD_MS,
    )
    return () => clearTimeout(timer)
  }, [voicedAt])
  // ---- the watchdog (mesa task 1157) ----

  // What the page remembers of the agent between polls (`liveWatchdog.ts`),
  // and the notices this page has already posted this span — keyed on kind
  // and span start, so a post whose turn has not yet come back on the poll is
  // not posted again two seconds later. The server dedupes anyway; this keeps
  // the page from asking. Both refs: read and written off the poll, rendered
  // nowhere.
  const watchdog = useRef<Watchdog | null>(null)
  const noticed = useRef<Set<string>>(new Set())
  // The decision, run on every poll (from the transcript effect below, with
  // that poll's turns). The permission notice is edge-triggered on `blocked`,
  // which only a poll can change, so nothing needs judging between polls.
  function judgeWatchdog(state: LiveState, turns: readonly LiveTurn[]) {
    const current = state.session
    // Only a browser that is in the conversation authors a notice — the same
    // condition under which it speaks turns — so a page that merely has mesa
    // open on another machine never reports on a conversation it is not in.
    if (current === null || !isLive(current) || !unlocked) return
    if (watchdog.current?.sessionId !== current.id) {
      watchdog.current = initialWatchdog(current.id)
      noticed.current = new Set()
    }
    const before = watchdog.current
    watchdog.current = watchdogAfterPoll(before, {
      blocked: state.blocked ?? null,
      agentEnded: state.agent_ended ?? null,
    })
    // The span the server dedupes by: the working span, or the whole session
    // while nobody is working.
    const spanStart = current.working_since ?? current.started_at
    const post = (kind: LiveNotice) => {
      const key = `${kind}@${spanStart}`
      if (noticed.current.has(key)) return
      noticed.current.add(key)
      // Ambient like the played stamp: the turn arrives on the next poll
      // either way, and a failure is retried by the next span, not reported.
      sendLiveNotice(kind).then(
        () => refetch(),
        () => {},
      )
    }
    // Rising edge only: `blocked` is a 5s server-side cache, so the answered
    // prompt's new span still reads as blocked for a few polls, and a level
    // rule would report it a second time there.
    if (
      shouldNoticePermission({
        blocked: watchdog.current.blocked,
        wasBlocked: before.blocked,
        alreadyNoticed: noticeInSpan(turns, 'permission', spanStart),
      })
    ) {
      post('permission')
    }
    // The agent's run is over (naru task 1894): same edge rule, so a poll
    // that keeps answering it posts nothing more.
    if (
      shouldNoticeAgentEnded({
        agentEnded: watchdog.current.agentEnded,
        wasEnded: before.agentEnded,
        alreadyNoticed: noticeInSpan(turns, 'agent-ended', spanStart),
      })
    ) {
      post('agent-ended')
    }
  }
  // Pointed at the current render's closure below, beside `pump` and
  // `ended`, so the poll effect calls the latest one.
  const judge = useRef<typeof judgeWatchdog | null>(null)

  // Which session the held transcript belongs to. A new conversation is a new
  // transcript — going live again is a fresh session with its own turns, and
  // the old ones must not be merged in above them.
  const shown = useRef<number | null>(null)
  // Turns this component has already taken in hand. `played_at` only comes
  // back on the next poll, so without this the two seconds after a turn starts
  // would start it again; a turn that failed to speak stays here too, which is
  // what keeps one bad turn from wedging the run on itself.
  const handled = useRef<Set<number>>(new Set())
  // Turns whose *action* this browser has already performed (mesa task 1267).
  // A second set rather than a second use of `handled`, because the two
  // answer different questions — see `liveTurns.ts::actsOn`. Every browser
  // showing the conversation follows a `navigate` and a sidebar fold, exactly
  // once each; only the speaker says the words, and a page that skips the
  // words must leave the turn re-considerable for whoever gets the voice.
  const performed = useRef<Set<number>>(new Set())
  // The latest transcript for the run, which advances from a media event long
  // after the render that scheduled it.
  const held = useRef<LiveTurn[]>(turns)
  // Bumped by every Attach and Detach press, so an Attach whose transcript
  // re-read (naru task 2285) outlives a later press does not claim the voice.
  const attachPress = useRef(0)

  useEffect(() => {
    if (!data) return
    const arriving = data.session?.id ?? null
    // Decided here and not inside a `setTurns` updater: an updater runs at the
    // next render, by which point `shown.current` below has already been moved
    // on — so the comparison inside one is always true and the transcript is
    // never dropped. That was the replay of task 862: ending a conversation
    // cleared `handled` (checked here, synchronously) while keeping every turn
    // it applied to, and the run said the whole thing over again.
    const { turns: next, fresh } = transcriptFor(
      held.current,
      shown.current,
      arriving,
      data.turns,
    )
    setTurns(next)
    if (fresh) {
      shown.current = arriving
      handled.current = new Set()
      performed.current = new Set()
    }
    cursor.current = advanceCursor(cursor.current, data.turns)
    // The watchdog judges this poll against *this poll's* transcript, never
    // the `turns` state (set above, seen next render), so a notice this poll
    // carries back is already seen by the span check.
    judge.current?.(data, next)
  }, [data])

  useEffect(() => {
    held.current = turns
  }, [turns])

  // ---- the whiteboard (mesa task 1071) ----

  // The boards this conversation has pushed, off the poll above rather than a
  // second one: `LiveState.boards` is bodiless and capped at twenty, so the
  // whole history rides on the two-second read the hub already makes.
  // Memoised so the panel's own view is not recomputed on every render of
  // this component — only when a poll actually changed the history.
  const boards = useMemo(() => data?.boards ?? [], [data])
  // The global history (naru task 1735): boards from every session, so the
  // panel survives a conversation ending. The first page (10 newest, plus
  // every pinned board) is fetched on mount and again when the poll's newest
  // board changes or the conversation starts/ends; "more" adds older pages.
  const [boardHistory, setBoardHistory] = useState<BoardHistory>(emptyBoardHistory)
  const pollNewest = newestBoardId(boards)
  const loadFirstBoardPage = useCallback(() => {
    getLiveBoardHistory().then(
      (page) => setBoardHistory((prev) => foldFirstPage(prev, page)),
      () => {},
    )
  }, [])
  useEffect(() => {
    loadFirstBoardPage()
  }, [loadFirstBoardPage, pollNewest, live])
  const boardHistoryRef = useRef(boardHistory)
  const pollBoardsRef = useRef(boards)
  useEffect(() => {
    boardHistoryRef.current = boardHistory
    pollBoardsRef.current = boards
  }, [boardHistory, boards])
  const moreBoards = useCallback(() => {
    const before = olderCursor(boardHistoryRef.current, pollBoardsRef.current)
    if (before === null) return
    getLiveBoardHistory(before).then(
      (page) => setBoardHistory((prev) => foldOlderPage(prev, page)),
      () => {},
    )
  }, [])
  const pinBoard = useCallback(
    (id: number, pinned: boolean) => {
      pinLiveBoard(id, pinned).then(
        () => {
          loadFirstBoardPage()
          refetch()
        },
        () => {},
      )
    },
    [loadFirstBoardPage, refetch],
  )
  // What the panel steps through: history, pins and the poll, one list.
  const panelBoards = useMemo(() => mergeBoards(boardHistory, boards), [boardHistory, boards])
  // The newest board this component has already accounted for
  // (`liveBoard.ts::boardSeenFor`) — `null` until the first poll that carries
  // any boards at all. Applied during render rather than in an effect,
  // `useFetch.ts`'s pattern: the answer is a pure function of the poll, and
  // `boardSeenFor` hands back the value unchanged on every tick where nothing
  // moved, so this settles in one pass with no side effect of its own — the
  // decision of what a *newer* id should *do* (below) is kept out of this
  // block on purpose (mesa task 1447 fix round, finding 5).
  const [boardSeen, setBoardSeen] = useState<number | null>(null)
  const nextBoardSeen = boardSeenFor(boardSeen, boards)
  if (nextBoardSeen !== boardSeen) setBoardSeen(nextBoardSeen)
  // What `boardSeen` read the moment the very first `GET /api/live` response
  // actually arrived (mesa task 1447 fix round 2) — `undefined` until then,
  // distinct from `null` (a real answer that simply carried no boards yet).
  // Captured from `data` rather than from the expand effect's own mount
  // timing: an effect fires once on mount before any poll has answered, so
  // consuming a baseline there raced the first poll's boards in — a reload
  // with a board already pushed read as a brand new push before the poll
  // that would have told this component otherwise ever landed (the bug this
  // baseline exists to fix). `data` and `boardSeen` are already in step by
  // the time either effect below runs, `boardSeen`'s own render-time sync
  // above having settled in the same commit — so the value captured here is
  // exactly what that first response said, boards included.
  const boardSeenBaseline = useRef<number | null | undefined>(undefined)
  useEffect(() => {
    if (data === null || boardSeenBaseline.current !== undefined) return
    // Seeds silently: whatever this first response's boards already are is
    // the baseline, not a push — a page reloaded mid-conversation must show
    // whether the person left it hidden (`mesa-live-board-hidden`),
    // not force every board open again just because this mount has never
    // seen it before (mesa task 1447 fix round 1).
    boardSeenBaseline.current = boardSeen
  }, [data, boardSeen])
  // Only a `boardSeen` that changes *after* the baseline above was captured
  // is a board the agent pushed *instead of* saying something, so only that
  // one expands the section and opens the panel — the reopen button's own
  // effect, performed automatically. A conversation with no boards at load
  // (`boardSeenBaseline.current === null`) whose first board is pushed later
  // still expands, since that later value is not the baseline.
  useEffect(() => {
    // The decision lives inside its own function, the `frozenSize` effect's
    // own shape, rather than at the effect's top level.
    const settle = () => {
      if (boardSeenBaseline.current === undefined) return
      if (boardSeen === boardSeenBaseline.current) return
      // The conversation ended or its boards were cleared: nothing to expand
      // or open for a board that no longer exists.
      if (boardSeen === null) return
      // A board push shows the whiteboard; only the old aside holds both in
      // one panel, so only it must be opened as well.
      showBoard()
      if (!dockRef.current) setOpen(true)
    }
    settle()
  }, [boardSeen, showBoard, setOpen])
  const hasBoards = panelBoards.length > 0
  useEffect(() => {
    hasBoardsRef.current = hasBoards
  }, [hasBoards])
  // Whether each section is actually showing right now. Hiding either one, or
  // closing the panel altogether, takes it off screen without touching the
  // other's own state — `boardExpanded` is `false` with no boards at all
  // (there is nothing to show) as much as it is once hidden.
  const panes = visiblePanes(layout, hasBoards)
  // Docked, the board panel is showing whenever it is on screen (it carries
  // its own empty state) and the chat panel is always its own panel.
  const boardExpanded = dock ? dock.boardVisible : panes.board
  const chatExpanded = dock ? true : panes.chat
  // The board on screen *now*: the old aside needs the whole panel open too.
  const boardShown = dock ? boardExpanded : open && boardExpanded

  // The person's ink on the boards (mesa task 1353), by board id — held here
  // rather than in the panel because a turn this component sends is what
  // carries it (`post`). Local to this browser until then. A board that leaves
  // the history takes its ink with it; only once the poll has answered, since
  // `boards` is empty before that and would read as every board gone.
  const [ink, setInk] = useState<InkBook>(emptyInkBook)
  if (data) {
    const prunedInk = pruneInk(ink, panelBoards)
    if (prunedInk !== ink) setInk(prunedInk)
  }
  const inkRef = useRef(ink)
  useEffect(() => {
    inkRef.current = ink
  }, [ink])
  // The one write path for the ink outside the prune above: the ref moves in
  // the same call as the state, so a queued post that runs before the next
  // render reads what the last send left rather than what it carried.
  const updateInk = useCallback((update: (book: InkBook) => InkBook) => {
    const next = update(inkRef.current)
    inkRef.current = next
    setInk(next)
  }, [])
  // The board's ink lives on the server too (mesa task 1582), so it outlives a
  // send and a reload. Restored the first time a board is shown — merged under
  // anything drawn meanwhile — and saved (debounced) whenever a board's entry
  // in the book changes. A board is never saved before its restore has
  // settled, or a stroke drawn first would replace the saved ink; a restore
  // that fails twice settles anyway (that board's saved ink is then lost to
  // the next save). Saves run one at a time per board, each sending the book
  // as it stands when it runs, so a slow one cannot land after a later one.
  const inkRequested = useRef(new Set<number>())
  const inkRestored = useRef(new Set<number>())
  const inkSaved = useRef(new Map<number, BoardInk>())
  const inkTimers = useRef(new Map<number, ReturnType<typeof setTimeout>>())
  const inkChains = useRef(new Map<number, Promise<void>>())
  const scheduleInkSave = useCallback((boardId: number, delay: number, saveNow: () => void) => {
    clearTimeout(inkTimers.current.get(boardId))
    inkTimers.current.set(boardId, setTimeout(saveNow, delay))
  }, [])
  // The retry re-enters the save it is part of, through a ref.
  const saveInkRef = useRef<(boardId: number) => void>(() => {})
  const saveInk = useCallback(
    (boardId: number) => {
      clearTimeout(inkTimers.current.get(boardId))
      inkTimers.current.delete(boardId)
      const run = async () => {
        const board = inkRef.current[boardId]
        if (board === undefined) return
        try {
          await putLiveBoardInkState(boardId, serializeInk(board))
        } catch {
          // The page's copy is still the live one: try again shortly.
          inkSaved.current.delete(boardId)
          scheduleInkSave(boardId, 5000, () => saveInkRef.current(boardId))
        }
      }
      inkChains.current.set(
        boardId,
        (inkChains.current.get(boardId) ?? Promise.resolve()).then(run),
      )
    },
    [scheduleInkSave],
  )
  useEffect(() => {
    saveInkRef.current = saveInk
  }, [saveInk])
  const restoreInk = useCallback(
    (boardId: number) => {
      if (inkRequested.current.has(boardId)) return
      inkRequested.current.add(boardId)
      const settle = (state: unknown) => {
        inkRestored.current.add(boardId)
        const saved = deserializeInk(state)
        const local = inkRef.current[boardId]
        const edited = local !== undefined && (local.strokes.length > 0 || local.images.length > 0)
        if (saved !== null) updateInk((book) => hydrateInk(book, boardId, saved))
        const board = inkRef.current[boardId]
        if (board === undefined) return
        inkSaved.current.set(boardId, board)
        // Local edits made while the answer was on its way are not on the server.
        if (edited) scheduleInkSave(boardId, 500, () => saveInk(boardId))
      }
      getLiveBoardInkState(boardId).then(
        ({ state }) => settle(state),
        () =>
          getLiveBoardInkState(boardId).then(
            ({ state }) => settle(state),
            () => settle(null),
          ),
      )
    },
    [updateInk, saveInk, scheduleInkSave],
  )
  useEffect(() => {
    for (const [key, board] of Object.entries(ink)) {
      const boardId = Number(key)
      if (!inkRestored.current.has(boardId)) continue
      if (inkSaved.current.get(boardId) === board) continue
      inkSaved.current.set(boardId, board)
      scheduleInkSave(boardId, 500, () => saveInk(boardId))
    }
  }, [ink, saveInk, scheduleInkSave])
  // A tab sent to the background or closed may never run its timers again:
  // save now.
  useEffect(() => {
    const flush = () => {
      for (const boardId of [...inkTimers.current.keys()]) saveInk(boardId)
    }
    const onVisibility = () => {
      if (document.visibilityState === 'hidden') flush()
    }
    document.addEventListener('visibilitychange', onVisibility)
    window.addEventListener('pagehide', flush)
    return () => {
      document.removeEventListener('visibilitychange', onVisibility)
      window.removeEventListener('pagehide', flush)
    }
  }, [saveInk])
  // The panel's flatten, which only it can perform — it sees the pixels.
  const flattenInk = useRef<InkFlatten | null>(null)
  // Which board the panel is showing, set by the panel for the view line.
  const boardShowing = useRef<number | null>(null)

  // A picture the person pasted into the capture box (mesa task 1475),
  // staged here until the turn it rides on is sent — one at a time, unlike
  // the ink book, since a paste replaces whatever was staged before it.
  const [pastedImage, setPastedImage] = useState<StagedImage | null>(null)
  const pastedImageRef = useRef(pastedImage)
  useEffect(() => {
    pastedImageRef.current = pastedImage
  }, [pastedImage])

  // The chat input folds away when it is not in use (naru task 2311,
  // `liveComposerReveal.ts`): the mouse near the chat's bottom edge, focus
  // inside the box, or unsent text keeps it out. Whether a device without
  // hover hides it at all is CSS's call.
  const [composerHovered, setComposerHovered] = useState(false)
  const [composerFocused, setComposerFocused] = useState(false)
  const composerRef = useRef<HTMLDivElement | null>(null)
  const composerHideTimer = useRef<number | undefined>(undefined)
  const composerInZone = useRef(false)
  useEffect(() => () => window.clearTimeout(composerHideTimer.current), [])
  const composerHover = (inside: boolean) => {
    composerInZone.current = inside
    if (inside) {
      window.clearTimeout(composerHideTimer.current)
      composerHideTimer.current = undefined
      setComposerHovered(true)
    } else if (composerHideTimer.current === undefined) {
      composerHideTimer.current = window.setTimeout(() => {
        composerHideTimer.current = undefined
        setComposerHovered(false)
      }, COMPOSER_HIDE_DELAY_MS)
    }
  }

  // Whether the board holds unsent ink (mesa task 1353) — the same book
  // `LiveBoardPanel` reads to decide the same thing for its own controls.
  // While it does, the board section's own size is pinned (below) so a panel
  // resize or an arrangement switch cannot shrink it out from under the
  // strokes.
  const frozen = frozenBoard(ink) !== null
  useEffect(() => {
    dockRef.current?.setBoardFrozen(frozen)
  }, [frozen])
  const boardSectionRef = useRef<HTMLDivElement | null>(null)
  const [frozenSize, setFrozenSize] = useState<{ width: number; height: number } | null>(
    null,
  )
  useEffect(() => {
    // Measured once, at the first stroke: a later render while still frozen
    // must not re-measure a section the freeze itself is holding still. The
    // measurement lives inside its own function, `LiveBoardPanel`'s own box-
    // measuring effect's shape, rather than at the effect's top level.
    const settle = () => {
      if (!frozen) {
        setFrozenSize(null)
        return
      }
      setFrozenSize((prev) => {
        if (prev !== null) return prev
        const rect = boardSectionRef.current?.getBoundingClientRect()
        return rect === undefined ? prev : { width: rect.width, height: rect.height }
      })
    }
    settle()
  }, [frozen])

  // Which stored width the resize handle edits right now, read from inside
  // `mousemove`/`mouseup` handlers set up long after the render that changed
  // this — the `armed` ref's own pattern.
  const boardExpandedRef = useRef(boardExpanded)
  useEffect(() => {
    boardExpandedRef.current = boardExpanded
  }, [boardExpanded])

  // The divider between the two sections (mesa task 1447): its own drag,
  // independent of the panel's own width drag below. `sectionsRef` is the
  // flex row/column both sections sit in, so the drag can read its own extent
  // whichever way it is laid out.
  const [ratioResizing, setRatioResizing] = useState(false)
  const sectionsRef = useRef<HTMLDivElement | null>(null)
  const ratioRef = useRef(layout.ratio)
  const swappedRef = useRef(layout.swapped)
  useEffect(() => {
    swappedRef.current = layout.swapped
  }, [layout.swapped])
  useEffect(() => {
    ratioRef.current = layout.ratio
  }, [layout.ratio])

  // The view line (mesa task 1424, `liveView.ts`): built when it is sent — a
  // turn at submit, a route report when it fires — from refs refreshed every
  // render, so neither `reportRoute` nor a queued post closes over a stale
  // panel state and nothing is rebuilt when a panel moves.
  const viewNow = useRef<() => string>(() => '')
  useEffect(() => {
    viewNow.current = () =>
      viewLine({
        projectId: activeProjectId,
        projectName:
          activeProjectId === null ? null : (projectNames.current.get(activeProjectId) ?? null),
        section: sectionFor(window.location.hash),
        item: currentContext()?.label ?? null,
        chatOpen: open,
        agentsOpen: !agentsCollapsed,
        agentDetail: agentsLabel(openAgents()),
        boardOpen: hasBoards && boardShown,
        boardId: boardShowing.current,
        navCollapsed,
        staleBuild: pageStale(),
      })
  })

  // The transcript follows the conversation: a spoken reply the reader cannot
  // see is the one thing the panel must never do. The clip-hidden closed state
  // still lays out, so this works whether or not it is open.
  // It follows only while the reader is at (within a few px of) the bottom: the
  // 2s poll hands `turns` a fresh array every time, so an unconditional jump
  // yanked a reader who had scrolled up back down. Scrolled away, a "jump to
  // latest" pill counts what arrived since (`awayAt` = the turn count then).
  const scroller = useRef<HTMLDivElement | null>(null)
  const stuck = useRef(true)
  const [awayAt, setAwayAt] = useState<number | null>(null)
  // The person's own new turn, typed or spoken, always brings the transcript
  // back down (naru task 2312); the scroll it causes clears `awayAt`. Turn
  // ids are db-global and increasing, so this high-water mark needs no reset
  // when the session changes.
  const seenTurnId = useRef(0)
  useEffect(() => {
    if (ownTurnSince(turns, seenTurnId.current)) stuck.current = true
    for (const t of turns) seenTurnId.current = Math.max(seenTurnId.current, t.id)
    const el = scroller.current
    if (el && stuck.current) el.scrollTop = el.scrollHeight
  }, [turns, open, captionChars])
  // The scroller shrinks when the auto-hiding composer reveals (naru task
  // 2311); while following, stay pinned, or the newest lines slip under it and
  // the next small scroll reads as having left the bottom.
  const scrollerRef = useCallback((el: HTMLDivElement | null) => {
    scroller.current = el
    if (!el) return
    const ro = new ResizeObserver(() => {
      if (stuck.current) el.scrollTop = el.scrollHeight
    })
    ro.observe(el)
    return () => {
      ro.disconnect()
      scroller.current = null
    }
  }, [])
  function onTranscriptScroll() {
    const el = scroller.current
    if (!el) return
    const near = isNearBottom(el.scrollTop, el.scrollHeight, el.clientHeight)
    stuck.current = near
    setAwayAt((prev) => (near ? null : (prev ?? turns.length)))
  }
  function jumpToLatest() {
    const el = scroller.current
    if (!el) return
    stuck.current = true
    setAwayAt(null)
    el.scrollTop = el.scrollHeight
  }

  // ---- playback ----

  // One element and one clock for the life of the app (see the module note):
  // a press reaches them directly, and every later turn reuses what that press
  // unlocked.
  const player = useRef<HTMLAudioElement | null>(null)
  const clock = useRef<AudioContext | null>(null)
  // The audible "sent" cue (mesa task 1620): a chime when a user turn is
  // posted (the pulse that followed it was removed, naru task 2611). Decisions in
  // `liveThinkingCue.ts`; this is only its context and its state.
  const thinkingCue = useRef<ThinkingCue | null>(null)
  const [thinking, setThinking] = useState<ThinkingState>(IDLE)
  const thinkingRef = useRef<ThinkingState>(IDLE)
  const speakingRef = useRef(false)
  useEffect(() => {
    thinkingRef.current = thinking
    speakingRef.current = speaking
  }, [thinking, speaking])
  const decoded = useRef<SpeechStream | null>(null)
  // The request the audio is arriving on. Held outside the stream because the
  // route answers only once the synthesiser has audio: until then there is no
  // transport to stop.
  const fetching = useRef<AbortController | null>(null)
  // Which press is current, so a turn abandoned before it sounded can tell.
  const press = useRef(0)
  // The turn the player is actually on — ahead of anything a render knows,
  // since the run advances from a media event.
  const sounding = useRef<number | null>(null)
  // The run's own advance, wired through a ref: a decoded turn's callbacks are
  // set inside its own press, before the turn that follows it exists.
  const pump = useRef<() => void>(() => {})
  const ended = useRef<(id: number) => void>(() => {})
  // The turn a replay press (mesa task 1449) put on the player, or null. State
  // as well as a ref, the `paused`/`speechMuted` pairing: the ref is what the
  // media callbacks and `run()` read (they fire long after the render that
  // changed it), the state is what a bubble's button reads to draw itself.
  // `sounding` still names whatever the player is actually on — a replay is on
  // it exactly like a live turn — so this is only "is that turn a replay",
  // never a second copy of which turn is playing.
  const [replayingId, setReplayingIdState] = useState<number | null>(null)
  const replaying = useRef<number | null>(null)
  const setReplaying = useCallback((next: number | null) => {
    replaying.current = next
    setReplayingIdState(next)
  }, [])

  const releasePlayer = useCallback(() => {
    press.current += 1
    sounding.current = null
    setCaptionId(null)
    fetching.current?.abort()
    fetching.current = null
    decoded.current?.stop()
    decoded.current = null
    const el = player.current
    if (el) {
      el.pause()
      // `removeAttribute` rather than `src = ''`: the empty string is a URL the
      // element would go on to load and fail, which is an `error` this
      // component would have to tell from a real one.
      el.removeAttribute('src')
      el.load()
    }
  }, [])

  // Stamping a turn spoken is ambient: the route is idempotent and the
  // component's own `handled` set is what stops a repeat, so a failed stamp is
  // forgotten rather than reported.
  const markPlayed = useCallback((id: number) => {
    markLiveTurnPlayed(id).catch(() => {})
  }, [])

  // The decode-it-yourself path: fetch the same URL and schedule each piece on
  // the Web Audio clock as it lands. No range request is involved, which is
  // the whole reason Apple's media stack refused the element.
  const playDecoded = useCallback(
    (id: number, ctx: AudioContext) => {
      const attempt = press.current
      const failed = (err: unknown) => {
        if (press.current !== attempt) return
        setActionError(err instanceof Error ? err.message : String(err))
        setSpeaking(false)
        setCaptionId(null)
        sounding.current = null
        // A replay that failed to decode is not a live turn ending — it never
        // reached `markPlayed` and must not: clear the button rather than
        // stamping anything.
        if (replaying.current === id) setReplaying(null)
        // A turn that never sounded is a turn that ended: the conversation
        // moves on rather than stopping on it.
        pump.current()
      }
      const request = new AbortController()
      fetching.current = request
      void playSpeechStream(
        liveSpeakUrl(id),
        ctx,
        {
          onPlaying: () => {
            if (press.current !== attempt) return
            setSpeaking(true)
            // Sounding is the only evidence this browser needed decoding; a
            // fallback that failed too says nothing about its media stack.
            setDecodes(true)
          },
          onEnded: () => {
            if (press.current !== attempt) return
            ended.current(id)
          },
          onError: failed,
        },
        request.signal,
        decodeOutput(ctx),
      ).then(
        (stream) => {
          // Stopped, or another turn started, while the first bytes were on
          // their way: the audio this belongs to is already gone.
          if (press.current !== attempt) {
            stream.stop()
            return
          }
          decoded.current = stream
        },
        (err: unknown) => {
          // An abandoned press aborts its own request; that rejection is the
          // component's own doing and has nobody left to tell.
          if (request.signal.aborted) return
          failed(err)
        },
      )
    },
    [setSpeaking, setReplaying],
  )

  // Speaks one turn, whatever was sounding before. Called from the run rather
  // than from a click — the element and the clock `Go live` unlocked are what
  // make that legal.
  function speak(id: number, ctx: AudioContext) {
    releasePlayer()
    const attempt = press.current
    sounding.current = id
    setSpeaking(false)
    // A replay re-hears a turn already on screen in full; only a first
    // hearing is captioned.
    setCaptionChars(0)
    setCaptionId(replaying.current === null ? id : null)
    setCaptionedIds((prev) => new Set(prev).add(id))
    const el = player.current
    if (!el) return
    if (decodes) {
      playDecoded(id, ctx)
      return
    }
    // The speed setting (mesa task 1560); both rates, since a new source
    // resets the playback rate to the default one.
    applyElementSpeed(el, getSpeechSpeed())
    // Routes the element through the level analyser for the header mark; a
    // context that is not running leaves it alone (`speechTap.tapElement`).
    // Once routed, the sound is only as live as the context: resume it first.
    tapElement(ctx, el)
    void ctx.resume()
    el.src = liveSpeakUrl(id)
    // A source that will not load arrives as the element's own `error` event,
    // which is where the fallback lives; the only rejection to report from here
    // is the browser refusing to start at all.
    el.play().catch((err: DOMException) => {
      if (err.name !== 'NotAllowedError' || press.current !== attempt) return
      setActionError('this browser would not start playback')
      sounding.current = null
      setCaptionId(null)
      ended.current(id)
    })
  }

  /** Silence — what ending the conversation does to the audio. */
  const silence = useCallback(() => {
    releasePlayer()
    setSpeaking(false)
  }, [releasePlayer, setSpeaking])

  /**
   * Replay (mesa task 1449): hears one bubble again on demand, on the same
   * player every live turn uses — there is exactly one `<audio>` for the
   * page's life, so a replay and the run can never fight over two of them.
   * Queues behind live speech rather than ever cutting it off (`run()`
   * already refuses to start while anything is sounding; this borrows that
   * same refusal), but switching from one replay to another is fine —
   * nothing but this browser is listening to hear the seam. `speak()` does
   * the actual work; `turnEnded` above is where the resulting end is told
   * apart from a live turn's and skips the stamp.
   */
  function startReplay(id: number) {
    const ctx = clock.current
    if (ctx === null) return
    if (speechMutedRef.current || pausedRef.current) return
    if (sounding.current !== null && replaying.current === null) return
    setReplaying(id)
    speak(id, ctx)
  }

  /** The second-press half of the button, and where every other way a replay
   *  stops (muting, pausing, ending the session) lands too. */
  function stopReplay() {
    if (replaying.current === null) return
    setReplaying(null)
    silence()
    pump.current()
  }

  function toggleReplay(id: number) {
    if (replaying.current === id) stopReplay()
    else startReplay(id)
  }

  /**
   * The pause branch of `togglePause` (task 882), factored out because a
   * spoken pause phrase (mesa task 1160, `livePausePhrase.ts`) performs the
   * same press from inside a capture effect. The turn sounding at the press is
   * handed back to the run first (`releaseForReplay`, mesa task 1161), so
   * Resume says it again from its start rather than skipping it — `End` does
   * no such thing, since its transcript resets anyway. Idempotent: a second
   * "hold on" while already paused finds nothing sounding, silences a player
   * that is already silent and writes a `true` that is already there. The ref
   * beside it is what the capture handlers call, since they fire long after
   * the render that made it.
   *
   * A replay button press (mesa task 1449, `replaying.current`) is never a
   * live turn the run is mid-way through, so it must not go through
   * `releaseForReplay` — that turn is very likely already in `handled` from
   * having been said once already, and deleting it there would hand it back
   * to the run as if it had never been spoken. It is cleared on its own
   * instead, same as any other way a replay stops.
   */
  const pauseNow = useCallback(() => {
    if (replaying.current !== null) setReplaying(null)
    else releaseForReplay(handled.current, sounding.current)
    silence()
    setPausedNow(true)
  }, [silence, setPausedNow, setReplaying])
  const pauseNowRef = useRef(pauseNow)
  useEffect(() => {
    pauseNowRef.current = pauseNow
  }, [pauseNow])

  // Only the client holding the speaker claim captures (naru task 2095): two
  // pages joined to one conversation both heard and both posted each line.
  // `elsewhere` is joined here with the claim on another client — the mic
  // shuts, the hint says so, and the mic press takes the claim back. Under a
  // native host that hands the mic to naru-audio the host holds the claim
  // under its own id, so there the claim counts as this page's (naru task
  // 2201, `liveMicControl.ts::micSwitch`).
  const hostOwnsMic = native !== null
  const {
    capturing,
    elsewhere,
    waiting: micWaiting,
    on: micOn,
    offLabel: micOffLabel,
  } = micSwitch({
    unlocked,
    speaker: session?.speaker ?? null,
    client,
    hostOwnsMic,
    micReady,
    muted,
  })
  const elsewhereRef = useRef(false)
  useEffect(() => {
    elsewhereRef.current = elsewhere
  }, [elsewhere])
  // Read by `postNow`, which runs from the post queue after the render that
  // queued it (naru task 2203, `liveMicControl.ts::utteranceClient`).
  const hostOwnsMicRef = useRef(false)
  useEffect(() => {
    hostOwnsMicRef.current = hostOwnsMic
  }, [hostOwnsMic])
  // The steady question — is the person talking to mesa through the microphone
  // — which is what the composer's hint and placeholder read. Deliberately not
  // `wantsMic` below: that one goes false for the length of every reply, and
  // a hint that flickers with playback is decided by playback timing rather
  // than by any rule.
  const recognizes = recognizesSpeech({
    live,
    joined: capturing,
    supported,
    blocked,
    paused,
    muted,
  })
  // The handlers below run from media events and the run itself, long after
  // the render whose `live`/`unlocked` they must judge by — so the current
  // pair rides in a ref, the same pattern as `pump`.
  const armed = useRef({ live, unlocked })
  useEffect(() => {
    armed.current = { live, unlocked }
  }, [live, unlocked])
  // A spoken pause phrase also cuts the agent's turn (naru task 1890). Fire
  // and forget: a failed interrupt (no agent, no session, offline) never
  // blocks the pause, so the rejection is swallowed.
  const workingRef = useRef(session?.working_since != null)
  useEffect(() => {
    workingRef.current = session?.working_since != null
  }, [session?.working_since])
  const interruptOnPhrase = useRef(() => {})
  useEffect(() => {
    interruptOnPhrase.current = () => {
      if (
        shouldInterruptAgent({
          live: armed.current.live,
          joined: armed.current.unlocked,
          working: workingRef.current,
        })
      ) {
        interruptLive().catch(() => {})
      }
    }
  })

  // Ambient vs live (naru task 1746), from naru-audio's `state` (naru task
  // 2210). Entering
  // pauses this page's run; leaving waits for a fresh poll before the page
  // may run again, so a stale poll cannot make it speak while the Mac
  // reclaims the voice (nothing pumps the run on `paused` alone).
  const applyAmbient = useCallback(
    (next: boolean) => {
      if (next && !ambientRef.current && armed.current.live) {
        setAmbientNow(true)
        pauseNowRef.current()
      } else if (!next && ambientRef.current) {
        setAmbientNow(false)
        // Then mirror Resume (`togglePause`): claim the voice and run, since
        // the run only advances on a turns change.
        void refetch().then(() => {
          setPausedNow(false)
          claimVoice()
          pump.current()
        })
      }
    },
    [setAmbientNow, setPausedNow, refetch, claimVoice],
  )
  const applyAmbientRef = useRef(applyAmbient)
  useEffect(() => {
    applyAmbientRef.current = applyAmbient
  }, [applyAmbient])
  // A plain browser has no host to push the mode (naru task 2374): it follows
  // the audio server's listener as the session's `ambient` reports it.
  // Entering waits, like `ambientRequestStep`, until the run has nothing
  // sounding or pending or `AMBIENT_SAY_GRACE_MS` has passed, so an agent's
  // `naru live ambient on --say` line is heard before the page goes quiet.
  const lastHostAmbient = useRef<boolean | null>(null)
  useEffect(() => {
    if (native !== null) return
    const prev = lastHostAmbient.current
    lastHostAmbient.current = reportedHostAmbient
    if (!live || !unlocked) return
    const step = reportedAmbientStep(prev, reportedHostAmbient, ambientRef.current)
    if (step === null) return
    if (!step) {
      applyAmbientRef.current(false)
      return
    }
    const since = Date.now()
    const tick = () => {
      if (ambientRef.current) return true
      const idle =
        sounding.current === null && pendingTurns(held.current, handled.current).length === 0
      if (!idle && Date.now() - since < AMBIENT_SAY_GRACE_MS) return false
      applyAmbientRef.current(true)
      return true
    }
    if (tick()) return
    const timer = window.setInterval(() => {
      if (tick()) window.clearInterval(timer)
    }, 500)
    return () => window.clearInterval(timer)
  }, [native, reportedHostAmbient, live, unlocked])

  // The native host's gesture-setup callbacks and its `ready`.
  useEffect(() => {
    if (native === null) return
    return installNativeHost(window as unknown as Record<string, unknown>, native)
  }, [native])

  // Joining opens the microphone (mesa task 917) through the control socket's
  // `start` (`mode: "live"`, below `toggleListening`). The page-side
  // `micOpenedFor` that used to unmute here is gone with the page's own mute
  // (naru task 2179).
  // Tell the native host which conversation to capture for.
  const sessionId = session?.id ?? null
  useEffect(() => {
    native?.post(stateMessage({ session: sessionId, live, joined: unlocked, paused, speechMuted }))
  }, [native, sessionId, live, unlocked, paused, speechMuted])

  // The recognizer's handlers are set once per start and post sentences long
  // after the render that installed them, so they read through a ref rather
  // than a closure over a stale `post`.
  const postRef = useRef<(text: string, carriesMedia?: boolean) => Promise<void>>(() =>
    Promise.resolve(),
  )
  const draftRef = useRef('')

  /** The one write path for the draft: state for the render, a ref for `send`. */
  const updateDraft = useCallback((value: string) => {
    draftRef.current = value
    setDraft(value)
  }, [])

  // ---- the microphone (liveRecognition.ts, liveDevices.ts) ----

  // A pick made in the Mic panel (naru task 3078) is this chooser's pick too.
  useEffect(() => {
    const follow = () => {
      setStoredInput(readInputChoice())
      setRefusedInput(null)
    }
    window.addEventListener(INPUT_EVENT, follow)
    return () => window.removeEventListener(INPUT_EVENT, follow)
  }, [])

  /**
   * The microphones this machine offers. Asked on mount, again on every
   * `devicechange` (a headset plugged in mid-conversation is the whole point
   * of the control), and again whenever a recognizer starts — a browser
   * redacts every device *label* until microphone permission has been granted,
   * and starting one is what grants it, so that is when the numbered
   * placeholders turn into real names.
   */
  const listInputs = useCallback(() => {
    const media = navigator.mediaDevices
    if (native !== null || !media?.enumerateDevices) return
    media
      .enumerateDevices()
      .then((devices) => {
        const next = audioInputs(devices)
        setInputs((prev) => (sameInputs(prev, next) ? prev : next))
      })
      // A browser that will not enumerate offers no choice — which is exactly
      // what an empty list says, and there is nothing else worth reporting:
      // the conversation still listens through the default.
      .catch(() => setInputs([]))
  }, [native])

  useEffect(() => {
    if (!supported) return
    listInputs()
    const media = navigator.mediaDevices
    if (!media?.addEventListener) return
    media.addEventListener('devicechange', listInputs)
    return () => media.removeEventListener('devicechange', listInputs)
  }, [supported, listInputs])

  // Whether the header offers the chooser at all — and, because the two must
  // never disagree, the same answer decides whether a device is routed. A
  // choice still in force under a withdrawn control is one nobody can undo:
  // unplug the second microphone and the dropdown goes, but without this the
  // survivor would still be opened through `getUserMedia` for ever rather than
  // falling back to the untouched call.
  //
  // `routes` only matters on the `'browser'` path (mesa task 957): the auris
  // path opens a stream through `getUserMedia` directly, and a `deviceId`
  // constraint on that call is understood by every browser that has
  // `getUserMedia` at all, so there is nothing to probe there — hence `true`
  // rather than the state below whenever `path !== 'browser'`.
  const choosesInput = offersInputChoice({
    supported: supported && native === null,
    routes: path === 'browser' ? routes : true,
    inputs,
  })
  // The device to listen through: the remembered one while it is still here
  // and still opens, and the browser's own default otherwise.
  const chosen =
    choosesInput && storedInput !== refusedInput
      ? chosenInput(storedInput, inputs)
      : DEFAULT_INPUT

  const wantsMic = shouldListen({
    live,
    joined: capturing,
    supported,
    blocked,
    paused,
    muted,
    speaking,
  })
  // The complement (mesa task 1160): the microphone is the way in *and* mesa
  // is speaking. Gates the barge-in capture effect below, which hears the
  // room for one thing only — a spoken pause phrase.
  const wantsBargeIn = shouldBargeIn({
    live,
    joined: capturing,
    supported,
    blocked,
    paused,
    muted,
    speaking,
  })
  // Whether the conversation still wants the microphone, for the handler that
  // learns the engine stopped: `onend` fires from the browser's own schedule,
  // outside any render, and it is where restarting is decided.
  const wants = useRef(wantsMic)
  useEffect(() => {
    wants.current = wantsMic
  }, [wantsMic])

  /**
   * Send the recording and let go of it (mesa task 889) — the held sentences
   * plus the one the engine has not settled yet, which is what the person had
   * just finished saying when they reached for the switch.
   *
   * Deliberately **not** gated on `paused`. That gate belongs to a single
   * pending final — the half-sentence a pause cut off — and does not transfer
   * to a recording made before the pause: those words were said to this
   * conversation, and destroying two minutes of them because the person
   * stepped out first is the one outcome nothing here can undo. A pause holds
   * the recording; only this sends it, and only ending the conversation throws
   * it away.
   *
   * Ordered rather than fired together: a split recording is still one thing
   * the person said.
   *
   * The typed box rides on the end (mesa task 1351): whatever was typed or
   * pasted while listening goes out in the same turn, after the speech, and
   * the box is cleared — but only when there was speech to carry it
   * (`heldFlush`), so every boundary that lands here, both engines' alike,
   * leaves a box typed alone for Enter.
   */
  const flushRecording = useCallback(() => {
    // Draft mode (naru task 2572): the turn lands in the box instead, and is
    // sent — the whole draft — only when it ends with "send it".
    if (!autoSendRef.current) {
      const heard = heldFlush(recordingRef.current, interimRef.current).join(' ')
      setRecordingNow('')
      setInterimNow('')
      if (!armed.current.live || heard === '') return
      const turn = draftTurn(draftRef.current, heard)
      if (!turn.send) {
        updateDraft(turn.draft)
        return
      }
      const text = turn.draft.trim()
      updateDraft('')
      if (text === '' && pastedImageRef.current === null) return
      // Cut at the server's cap like any recording; the last piece carries
      // the media.
      const pieces: string[] = []
      for (let i = 0; i < Math.max(text.length, 1); i += HELD_MAX) {
        pieces.push(text.slice(i, i + HELD_MAX))
      }
      pieces.reduce<Promise<void>>(
        (queue, piece, i) => queue.then(() => postRef.current(piece, i === pieces.length - 1)),
        Promise.resolve(),
      )
      return
    }
    const typed = draftRef.current
    const texts = heldFlush(recordingRef.current, interimRef.current, typed)
    setRecordingNow('')
    setInterimNow('')
    if (!armed.current.live) return
    if (texts.length > 0 && typed.trim() !== '') updateDraft('')
    // The ink, if there is new ink, rides on the last turn of the flush
    // (mesa task 1353), with the whole of what was said about it.
    const carrier = inkCarrier(texts.length)
    texts.reduce<Promise<void>>(
      (queue, text, i) => queue.then(() => postRef.current(text, i === carrier)),
      Promise.resolve(),
    )
  }, [setInterimNow, setRecordingNow, updateDraft])
  const flushRef = useRef(flushRecording)
  /** A recording's over-the-cap head: posted, or in draft mode put in the box. */
  const spillRef = useRef((text: string) => {
    if (autoSendRef.current) void postRef.current(text, false)
    else updateDraft(appendHeard(draftRef.current, text))
  })
  useEffect(() => {
    flushRef.current = flushRecording
  }, [flushRecording])
  // The one ordered chain every heard segment settles through (mesa task
  // 1154, `liveDrain.ts`). Component-level rather than a capture run's own,
  // because the listen switch tears the run down with segments still on their
  // way back from `auris`: the press `close()`s the chain, and when anything
  // is outstanding the flush becomes the step after the last of it — so the
  // next run's segments, enqueued behind that step, can never overtake what
  // the previous run heard. `hearing` is the chain's count, told to it here.
  const chainRef = useRef<SegmentChain | null>(null)
  if (chainRef.current === null) {
    // eslint-disable-next-line react-hooks/refs -- one-time lazy init; `flushRef` is read only when the chain flushes, never during render
    chainRef.current = new SegmentChain({
      flush: () => flushRef.current(),
      onOutstanding: setHearing,
    })
  }
  // The running capture effect's way of windowing the utterance still open
  // onto the chain, for the press to call *before* it closes the chain: the
  // effect's own cleanup runs a render later, and a cut chained there would
  // land behind the flush instead of in front of it. `null` while no capture
  // is running (the browser path, mesa speaking, a pause).
  const cutRef = useRef<(() => void) | null>(null)
  // The discard key's ledger (mesa task 1354, `liveCancel.ts`). Each press
  // of the switch off commits the stretch of listening it ends and each
  // `live-cancel` discards it; every capture run — either engine — remembers
  // the stretch it started in, so a segment still on its way back from
  // `auris`, or a final the recognizer's `stop()` delivers late, can tell it
  // was heard before a discard and never lands: not in this recording, and not
  // in the next one either, which a quick second Escape would otherwise have
  // opened in time to receive it. A committed stretch is immune, so a drain
  // the switch started still sends what the switch sent.
  const discardsRef = useRef<DiscardLedger | null>(null)
  if (discardsRef.current === null) discardsRef.current = new DiscardLedger()
  // Whether the mute in force is the discard key's own — the only mute the
  // same key may lift (`liveCancel.ts`). Any other press of the switch clears
  // it.
  const mutedByCancelRef = useRef(false)

  // The recording's other boundary (mesa task 917): silence, not just the
  // switch. A timeout re-armed on every dependency change, reading the live
  // answer through refs rather than the closure, because the person may have
  // gone silent well before this effect's own render. An open VAD segment or
  // a segment still on the chain withholds it (mesa task 1189): the clock
  // moves only on transcribed speech, so sound not yet judged may leave it
  // stale, and the held text must wait. Both are read through the ref and
  // the chain at fire time, deliberately *not* as dependencies: re-arming a
  // full wait on every segment edge would let a noisy room push the timer
  // for ever — the very bug — where the settle effect below asks once.
  // A recording that ends mid-sentence waits `graceMs` longer (naru task
  // 2648), so a thinking pause does not send half a question.
  const silenceVerdict = useCallback(
    () =>
      shouldFlushSilence({
        listening: wants.current,
        recording: recordingRef.current,
        interim: interimRef.current,
        idleMs: Date.now() - heardAt.current,
        idleThresholdMs: silenceWaitMs(
          `${recordingRef.current} ${interimRef.current}`,
          autoSendMs,
          graceMs,
        ),
        segmentOpen: segmentOpenRef.current,
        outstanding: chainRef.current?.outstanding ?? 0,
      }),
    [autoSendMs, graceMs],
  )
  useEffect(() => {
    if (!wantsMic || (recording.trim() === '' && interim.trim() === '')) return
    const timer = window.setTimeout(
      () => {
        if (silenceVerdict()) flushRef.current()
      },
      silenceWaitMs(`${recording} ${interim}`, autoSendMs, graceMs),
    )
    return () => window.clearTimeout(timer)
  }, [heardTick, wantsMic, recording, interim, autoSendMs, graceMs, silenceVerdict])
  // The settle (mesa task 1189): a timer the effect above withheld is not
  // re-armed by anything once the segment it waited on resolves to nothing —
  // a noise-only segment moves no clock and grows no recording — so the same
  // verdict is asked again the moment nothing is open or in flight, and a
  // wait that had already elapsed flushes now rather than never. Only the
  // settle edge is a dependency, so mesa finishing a reply (`wantsMic`
  // rising) still starts the wait fresh as it always has.
  useEffect(() => {
    if (segmentOpen || hearing > 0) return
    if (silenceVerdict()) flushRef.current()
  }, [segmentOpen, hearing, silenceVerdict])

  // The Listen press, for the chord: set each render beside `act`.
  const joinRef = useRef<() => void>(() => {})
  // What a mute or an unmute does to this page's capture: the press-time side
  // effects, run on the muted/unmuted edge of naru-audio's `state` (naru task
  // 2179) — so a mute from
  // another tab or the Mac behaves exactly like one pressed here.
  const applyMute = useCallback(
    (next: boolean, discard = false) => {
      // The ref first, before the cut and the close below: a segment that
      // settles from here on must read this change, and `setMutedNow` a few
      // lines down would only be re-affirming it.
      mutedRef.current = next
      mutedByCancelRef.current = next && discard
      if (next && discard) {
        // The discard key (mesa task 1354) is the switch off *without* the
        // send: nothing is cut onto the chain and nothing is flushed. The
        // generation moves first, so everything heard up to this press — the
        // utterance still open, a segment in flight, a late final — is
        // recognised as stale wherever it settles, and the recording and the
        // preview go now — unless the last switch-off is still draining, when
        // the recording is that committed stretch's, waiting on the flush
        // queued behind its segments, and nothing of this stretch can have
        // reached it yet (its segments are queued behind that flush).
        discardsRef.current!.discard()
        if (!chainRef.current?.draining) {
          setRecordingNow('')
          setInterimNow('')
        }
      } else if (next) {
        // The switch off is the send (mesa task 1154): the utterance still
        // open is cut onto the chain first, then the chain is closed — which
        // flushes at once when nothing is outstanding, and otherwise makes
        // the flush the step after the last segment already heard, so what
        // was still being transcribed at the press is sent with the rest
        // rather than dropped behind a recording already gone. The stretch is
        // committed first, so a discard pressed while it drains leaves it be.
        discardsRef.current!.commit()
        cutRef.current?.()
        chainRef.current?.close()
      } else if (!chainRef.current?.draining) {
        // The switch on starts a fresh recording, because a recording belongs
        // to the stretch of listening it was made in — unless the last
        // stretch is still draining, in which case what it holds is that
        // stretch's, waiting on the flush queued behind its segments, and the
        // new run's own segments are queued behind that flush.
        setRecordingNow('')
        setInterimNow('')
      }
      setMutedNow(next)
    },
    [setRecordingNow, setInterimNow, setMutedNow],
  )
  // The control socket (set by the effect below) and a discard
  // press waiting for naru-audio's answer.
  const controlRef = useRef<{ ws: WebSocket; ready: boolean } | null>(null)
  const pendingDiscardRef = useRef(false)
  const toggleListening = useCallback(
    (next: boolean, discard = false) => {
      // Intent only (naru task 2179): the switch flips when naru-audio's
      // `state` comes back, never before. Nothing to say it to — the socket
      // still connecting, or no `state` yet — is no press at all.
      const ctl = controlRef.current
      if (ctl === null || !ctl.ready || ctl.ws.readyState !== WebSocket.OPEN) return
      // Opening the microphone is a press that says "talk to me here", so it
      // claims the voice (mesa task 1267). Closing it gives nothing up: a
      // muted page still hears mesa, and moving the voice to another tab
      // because this one stopped talking would be a second surprise.
      if (!next) claimVoice()
      pendingDiscardRef.current = next && discard
      ctl.ws.send(intentFor(next))
    },
    [claimVoice],
  )
  // The control client itself (naru task 2179): while live and joined, one
  // `role: "control"` socket on the conversation keyed by the
  // session id. An accepted `state` (seq rising since the last `ready`) is the
  // only thing that unmutes this page; a dropped socket mutes it (capture must
  // not outlive the owner's word) and reconnects with backoff. The first
  // connect for a session asks for `live` — joining opens the microphone — and
  // a reconnect asks for the last mode it was told, so a daemon restart cannot
  // undo a mute; a conversation another socket holds keeps its own mode. That
  // last mode is kept in this tab's sessionStorage (naru task 2204), so a
  // reload of the same session asks for it too — a new session starts live.
  const applyMuteRef = useRef(applyMute)
  useEffect(() => {
    applyMuteRef.current = applyMute
  }, [applyMute])
  const [storedMicFor] = useState<MicFor | null>(() => {
    try {
      return readMicFor(window.sessionStorage.getItem(MIC_FOR_KEY))
    } catch {
      // Storage unavailable: nothing remembered, so the session starts live.
      return null
    }
  })
  const lastMicFor = useRef<MicFor | null>(storedMicFor)
  const controlSession = session?.id ?? null
  useEffect(() => {
    if (!live || !unlocked || controlSession === null) return
    const id = controlSession
    let stopped = false
    let attempt = 0
    let retry: number | undefined
    // Across reconnects, so naru-audio leaving ambient while the socket was
    // down still reads as the edge it was.
    let lastMode: string | null = null
    const connect = () => {
      const ws = new WebSocket(controlUrl(window.location))
      const ctl = { ws, ready: false }
      controlRef.current = ctl
      let lastSeq = 0
      ws.onopen = () => {
        ws.send(controlStart(conversationKey(id), seedMode(lastMicFor.current, id)))
        // A reopened stream is the server back from a restart, maybe at a new
        // build (naru task 2656).
        if (attempt > 0) requestBuildCheck()
      }
      ws.onmessage = (m) => {
        const ev = parseControlEvent(m.data)
        if (ev === null) return
        if (ev.kind === 'ready') {
          lastSeq = 0
          return
        }
        // A host that hands the mic to naru-audio pushes no level of its own
        // any more (naru-mac task 2057): naru-audio's reading drives the orb
        // and glow instead (naru task 2210). A plain browser measures its own
        // capture, so it ignores these.
        if (ev.kind === 'level') {
          if (!hostOwnsMicRef.current) return
          setLevel(ev.rms)
          if (levelVoiced(ev.rms, ev.gate, DEFAULT_VAD.onsetRms)) setVoicedAt(Date.now())
          return
        }
        if (!acceptState(lastSeq, ev.seq)) return
        lastSeq = ev.seq
        attempt = 0
        // Ambient, likewise, is naru-audio's mode under such a host — on an
        // edge only (`ambientEdge`), so a `state` raised for another reason
        // never overrides the page's own press.
        const edge = ambientEdge(lastMode, ev.mode)
        lastMode = ev.mode
        if (edge !== null && hostOwnsMicRef.current) applyAmbientRef.current(edge)
        const next = mutedFromMode(ev.mode)
        lastMicFor.current = { id, muted: next }
        try {
          window.sessionStorage.setItem(MIC_FOR_KEY, JSON.stringify(lastMicFor.current))
        } catch {
          // Best-effort: a reload without it starts live, as before.
        }
        // The pending discard is read only on a mute edge: the shared seq
        // also rises on another socket's `agent_speaking`, which must not
        // spend it and turn the discard into a send.
        if (next !== mutedRef.current) {
          const discard = pendingDiscardRef.current
          pendingDiscardRef.current = false
          applyMuteRef.current(next, discard)
        }
        if (!ctl.ready) {
          ctl.ready = true
          setMicReady(true)
        }
      }
      ws.onclose = () => {
        if (controlRef.current === ctl) controlRef.current = null
        pendingDiscardRef.current = false
        if (stopped) return
        setMicReady(false)
        if (!mutedRef.current) applyMuteRef.current(true)
        retry = window.setTimeout(connect, reconnectDelay(attempt++))
      }
    }
    connect()
    return () => {
      stopped = true
      window.clearTimeout(retry)
      const ctl = controlRef.current
      controlRef.current = null
      pendingDiscardRef.current = false
      if (ctl !== null) {
        ctl.ws.onclose = null
        ctl.ws.close()
      }
      setMicReady(false)
      // Leaving the conversation: nothing of this page is listening any more,
      // and the next one opens through its own `start`.
      setMutedNow(true)
      // Nor is the orb left on the last naru-audio reading.
      setLevel(0)
    }
  }, [live, unlocked, controlSession, setMutedNow])

  // The chord that opens and shuts the microphone (mesa task 887). A window
  // listener of the hub's own, in the shape of the command palette's, because
  // the person may be typing in the capture box (or any field): the switch
  // has to be reachable from inside a focused text field, which is the whole
  // reason it is a chord rather than a key — the `live-listen` action in
  // `keymap.ts`, rebindable from Settings since mesa task 1079.
  //
  // Always `preventDefault`, like the palette's: whatever the browser does
  // with this chord, the conversation's microphone is the stronger claim
  // while mesa is on screen.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // A held chord must not join and then immediately mute.
      if (e.repeat) return
      if (!matchesShortcut('live-listen', e, keymap)) return
      e.preventDefault()
      const what = listenChordAction(live, unlocked)
      // Not joined yet: the chord is the Listen press (joining opens the mic).
      if (what === 'join') joinRef.current()
      else if (what === 'toggle') toggleListening(!mutedRef.current && !elsewhereRef.current)
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [toggleListening, keymap, live, unlocked])

  // Keys pressed inside an `html` whiteboard (mesa task 1599). That frame is
  // an opaque-origin document, so its keydowns never reach the window
  // listeners above and below; the render route's relay posts them here and
  // they are re-dispatched on `window`, so every global shortcut behaves as if
  // the app had focus. Lives in the hub (mounted for the life of the app, one
  // listener however many frames show) rather than in `BoardFrame`, which
  // would re-dispatch once per frame. Only a message whose `source` is the
  // window of a `.live-board-frame` is believed, and its shape is checked.
  useEffect(() => {
    const onMessage = (m: MessageEvent) => {
      const key = parseBoardKey(m.data)
      if (!key) return
      const frames = document.querySelectorAll<HTMLIFrameElement>('iframe.live-board-frame')
      if (![...frames].some((f) => f.contentWindow !== null && f.contentWindow === m.source)) return
      window.dispatchEvent(
        new KeyboardEvent('keydown', { ...key, bubbles: true, cancelable: true }),
      )
    }
    window.addEventListener('message', onMessage)
    return () => window.removeEventListener('message', onMessage)
  }, [])

  // The discard key (mesa task 1354, `live-cancel`, Escape by default): the
  // person was interrupted mid-sentence, so what the microphone has heard and
  // not yet sent is dropped and the microphone muted; the same key again —
  // or the switch — opens it. A bare key, so `matchesShortcut` runs it past
  // `shouldIgnoreShortcut` like any other, with the capture box the one field
  // it is still claimed from (`keymap.ts`'s `CLAIMED_FROM`).
  //
  // Escape is also every dialog's, menu's and bar's way out, and those must
  // win. The hub mounts first and re-registers whenever its dependencies move,
  // so listener order proves nothing; instead the decision waits one task,
  // until every listener has had the keystroke, and stands down if any of
  // them `preventDefault`ed it (`liveCancelVerdict`). Nothing here prevents
  // it in turn, so a key the conversation does not want is never swallowed.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // A held key repeats, and each repeat would toggle discard and resume.
      if (e.repeat) return
      if (!matchesShortcut('live-cancel', e, keymap)) return
      window.setTimeout(() => {
        const verdict = liveCancelVerdict({
          live,
          joined: unlocked,
          supported,
          blocked,
          paused: pausedRef.current,
          muted: mutedRef.current,
          mutedByCancel: mutedByCancelRef.current,
          defaultPrevented: e.defaultPrevented,
          composing: e.isComposing,
        })
        if (verdict === 'discard') toggleListening(true, true)
        else if (verdict === 'resume') toggleListening(false)
      }, 0)
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [toggleListening, keymap, live, unlocked, supported, blocked])

  /**
   * One settled transcript into the held recording — the tail both server
   * capture paths share: the POST path's `send` below once a segment comes
   * back from `/api/live/transcribe`, and the streaming path's `final` event
   * (mesa task 1395). Everything the two differ in — when the silence clock
   * moves, what "still running" means — stays with each caller.
   */
  const holdSettled = useCallback(
    (raw: string) => {
      const text = utteranceFrom(correctVocabulary(raw, vocabRef.current))
      if (text === null) return
      // The preview is cleared here rather than waiting for the next
      // segment: the words it showed have just been recorded, and leaving
      // them under the box would read as a second sentence still coming.
      setInterimNow('')
      // A spoken "hold on" is the Pause button, not a sentence for the
      // agent (mesa task 1160): it is never held and never sent. Judged
      // before `mayHold`, so a phrase is a no-op rather than a recording
      // while already paused — and gated on the conversation still being
      // live *at delivery*, the same refs `mayHold` reads, because this
      // transcript may resolve after End (an `outlives` cut, most likely)
      // and a pause written then would outlive the falling edge that
      // clears it and start the next Go live silently paused.
      if (isPausePhrase(text)) {
        if (armed.current.live && !pausedRef.current) {
          interruptOnPhrase.current()
          pauseNowRef.current()
        }
        return
      }
      if (
        mayHold({
          live: armed.current.live,
          paused: pausedRef.current,
          muted: mutedRef.current,
          draining: chainRef.current!.draining,
        })
      ) {
        // Held, not posted (task 889): the recording is one turn, and the
        // person's own switch is what ends it. `flush` is only the cap.
        const grown = heldWith(recordingRef.current, text)
        setRecordingNow(grown.held)
        if (grown.flush !== null) spillRef.current(grown.flush)
      }
    },
    [setInterimNow, setRecordingNow],
  )

  /**
   * Opens the chosen microphone for a capture run, falling back to the
   * default once — the device ladder both server capture paths share (the
   * POST path below and the streaming path after it, mesa task 1395), so a
   * refusal, a fallback and the lines that report them cannot drift apart.
   * `open` is the run's own opener; `running` its run guard.
   */
  const openInput = useCallback(
    async (
      chosen: string,
      open: (constraint: MediaTrackConstraints | boolean) => Promise<void>,
      running: () => boolean,
    ) => {
      try {
        // `DEFAULT_INPUT` no longer means "no stream of mesa's own" the way it
        // did under `SpeechRecognition.start()` — capture always opens a
        // stream now. What the default choice means is "whatever device the
        // browser would pick": mesa needs its own microphone permission on
        // every path, not only the chosen-device one.
        await open(chosen === DEFAULT_INPUT ? true : { deviceId: { exact: chosen } })
      } catch (err: unknown) {
        if (!running()) return
        const name = err instanceof DOMException ? err.name : ''
        if (isMicRefusal(name)) {
          // Not an error the conversation recovers from: say so once, in the
          // status line, and leave the typed box as the way in.
          setBlocked(true)
          setActionError(`the microphone is unavailable (${name})`)
          // And send what it did hear (task 889). A refusal withdraws the
          // listen button — `blocked` is one of its four conditions — so the
          // recording would otherwise sit on screen with no control left to
          // deliver it.
          flushRef.current()
          return
        }
        if (chosen !== DEFAULT_INPUT) {
          // The named device is gone, or the permission behind it was
          // refused. Listen through the default rather than not at all — a
          // conversation that hears nothing is worse than one that hears the
          // wrong microphone — and say which it is, because the chooser above
          // will still be showing the device that is not being used.
          setActionError(
            `that microphone is unavailable (${
              err instanceof Error ? err.message : String(err)
            }) — listening through the default`,
          )
          // Asked once. A device that is gone drops out of `inputs` on its own
          // and needs nothing; one that is still listed and still refuses —
          // another application has it — would otherwise be asked again at
          // every reply, for ever, with the same failure and the same line.
          setRefusedInput(chosen)
          try {
            await open(true)
          } catch (err2: unknown) {
            if (running()) setActionError(err2 instanceof Error ? err2.message : String(err2))
          }
          return
        }
        setActionError(err instanceof Error ? err.message : String(err))
      }
    },
    [],
  )

  // Which way the server hears the person (mesa task 1395): on
  // `audio.engine = "naru-audio"` the microphone streams to the daemon over
  // its live socket rather than posting VAD-cut segments, so exactly one
  // of the two server capture effects below runs.
  const streams = audio?.engine === 'naru-audio'

  // Capture opens a stream and a worklet rather than a recognizer (mesa task
  // 956) — this is the auris half of the pair task 957 added, guarded on
  // `path === 'auris'` so it and the recognizer effect below are mutually
  // exclusive: nothing downstream of `flushRecording`/`markHeard` may learn
  // which of the two actually ran. It keeps the run-guard shape the
  // recognizer effect always had — `running`, flipped false by the cleanup —
  // for exactly the same reason: work still in flight when the conversation
  // stops wanting the microphone (mesa speaking, the person muting, the
  // conversation ending) must not write state into a component that has
  // moved on, or open a device nothing will ever listen to.
  //
  // `transcribes === null` is checked separately from `path`, and on both
  // capture effects: `path` above reads a pending probe as "no auris" so a
  // cold render never claims "neither can listen" for the moment before the
  // probe answers, but that approximation is only safe for what a render
  // *shows*, not for what an effect *starts*. This effect never reads
  // `'auris'` from a guessed `path` (a guess is always `'none'` or
  // `'browser'`), so the guard here changes nothing in practice — it is
  // written for symmetry with the recognizer effect below, where the same
  // guess *would* otherwise open a real microphone a beat before tearing it
  // down once the probe corrected it.
  useEffect(() => {
    if (native !== null || !wantsMic || transcribes === null || path !== 'auris' || streams) return
    let running = true
    // The stretch this run hears in (mesa task 1354): once the discard key
    // ends it, nothing this run heard is the person's to send.
    const stretch = discardsRef.current!.current
    const discarded = () => discardsRef.current!.isDiscarded(stretch)
    const cap = emptyCapture()
    // The rolling buffer of recent audio: bounded by `dropBefore` below to the
    // current utterance's pre-roll, since a page listening for an hour must
    // not hold an hour of it.
    let frames: CapturedFrame[] = []
    let vad = initialVad()
    // Mirrors `vad.startedAt !== null` into `segmentOpen`, written only when
    // it changes so the hub is not re-rendered per frame.
    let segmentWasOpen = false
    const trackSegment = () => {
      const open = vad.startedAt !== null
      if (open !== segmentWasOpen) {
        segmentWasOpen = open
        setSegmentOpenNow(open)
      }
    }
    // The level meter is throttled here rather than in `setLevel` itself: a
    // 128-sample block at 16 kHz is on the order of 125 blocks a second, and
    // re-rendering the hub that often for a bar nobody can watch move that
    // fast would cost far more than the meter is worth. A block only updates
    // the state once its level has moved by more than 0.03 or ~100ms have
    // passed since the last write.
    let lastLevelAt = 0
    let lastLevelValue = 0
    // Segments are transcribed **in order**: two overlapping posts could land
    // the halves of one thought the wrong way round, the same reasoning
    // `post()` already carries in this file for a split recording. Every
    // segment's `send` is enqueued on the component's chain rather than fired
    // directly — the chain, not a run-local promise, since mesa task 1154:
    // see `chainRef`.
    const chain = chainRef.current!

    /**
     * One finished utterance, windowed out of the rolling buffer, downsampled
     * and posted to `POST /api/live/transcribe`. What comes back is handed to
     * the **existing** held-recording path exactly as the old `onresult`
     * final branch did — same order, same guards — because everything
     * downstream (`heldWith`, `shouldFlushSilence`, `heldFlush`) is built
     * assuming a final arrives this way.
     *
     * `outlives` (mesa task 961) is for a segment windowed by `cutOpen`
     * rather than from `onFrame` — the sentence the person was still
     * finishing when mesa began to speak, or when they pressed the listen
     * switch, cut by `vadCut` because the effect is torn down before the VAD
     * would ever have reported it `ended` on its own. That send necessarily
     * starts after `running` has gone false, so the two `!running` early-outs
     * below are skipped for it — the same "not guarded on `running`"
     * carve-out the browser-recognizer path takes in its `onresult`, and for
     * the same reason: this text was heard before the teardown, so it is the
     * person's, not an echo, and belongs in the recording. The delivery-time
     * predicate (`mayHold`, `liveDrain.ts`) is still what decides whether it
     * actually lands, and does all the discriminating: a pause, or the
     * conversation having ended by the time this resolves, fail it; a mute
     * fails it too — *unless* the chain is still draining the press that
     * muted (mesa task 1154), in which case this segment was heard before
     * that press and is folded in for the flush queued behind it. So "mesa
     * started speaking and nothing else happened" and "the person switched
     * the microphone off" both reach the recording; a pause and an end do not.
     *
     * `lastLoudAt` is the segment's last loud frame (`endedAt` from `vadStep`
     * or `vadCut`): where the silence clock moves to if this segment turns
     * out to be speech (mesa task 1189, `speechHeardAt`).
     */
    const send = async (wav: Uint8Array, lastLoudAt: number, outlives = false) => {
      try {
        const { text: raw } = await transcribeAudio(toBase64(wav))
        if (!running && !outlives) return
        if (discarded()) return
        // A segment that came back is proof this page is still in touch, so
        // whatever the last failure was, it is over.
        setActionError(null)
        // The silence clock (mesa task 1189): restarted by sound that turned
        // out to be speech, backdated to when that speech ended — not by
        // every audible frame, which read a noisy room as the person still
        // talking and postponed the auto-send for as long as the noise ran.
        // A segment auris heard nothing in leaves the clock where it was.
        const heard = speechHeardAt(raw, lastLoudAt)
        if (heard !== null) markHeard(heard)
        holdSettled(raw)
      } catch (err: unknown) {
        if ((!running && !outlives) || discarded()) return
        // This effect only runs at all once the mount probe found auris
        // available (`path === 'auris'`), so a failure here is auris crashing
        // on this one clip, not the missing-binary case `listenPath` already
        // routed around (mesa task 957) — the two look identical from a 503,
        // and there is nothing this page can do with the difference. Say so,
        // and try the next utterance rather than ending listening outright or
        // switching paths mid-conversation over one bad segment.
        //
        // Hearing nothing is not a failure (mesa task 1389): the server
        // answers silence as 200 `{"text":""}` on both engines, which
        // `utteranceFrom` above drops without a word.
        const message = err instanceof Error ? err.message : String(err)
        setActionError(message)
      }
    }

    /**
     * Window the utterance still open, if any, onto the chain, and reset the
     * VAD so the same audio is never windowed twice. Called from the listen
     * switch's press through `cutRef` (mesa task 1154) and from the cleanup
     * below; the second call after a press finds a fresh VAD and cuts
     * nothing. The reasoning for cutting at all is the cleanup's, below.
     */
    const cutOpen = () => {
      const cut = vadCut(vad)
      // A discarded utterance is not even posted: the person asked for it to
      // be dropped, not transcribed and then ignored.
      if (cut !== null && cap.ctx !== null && !discarded()) {
        const wav = wavFromFrames(frames, cut.startedAt - PRE_ROLL_MS, cut.endedAt, cap.ctx.sampleRate)
        if (wav.length > 44) chain.enqueue(() => send(wav, cut.endedAt, true))
      }
      vad = initialVad()
      trackSegment()
    }
    cutRef.current = cutOpen

    const onFrame = (samples: Float32Array) => {
      const at = Date.now()
      frames.push({ at, samples })
      const rms = frameRms(samples)
      if (Math.abs(rms - lastLevelValue) > 0.03 || at - lastLevelAt > 100) {
        lastLevelValue = rms
        lastLevelAt = at
        setLevel(rms)
        // The last moment the person was audible (mesa task 1073), stamped
        // here because this is the only place a raw audio frame is in hand —
        // and only here, so the browser path (mesa task 957) leaves it `null`
        // and falls through to its own real `interim`, exactly as `level` and
        // `hearing` already do.
        //
        // Deliberately **inside** the throttle. `at` is a fresh number on
        // every frame, so a stamp outside it would re-render the hub at the
        // full ~125 blocks a second for the length of every sentence — the
        // exact cost the throttle above exists to avoid, and worse than the
        // meter's, since nothing bails out on an unchanged value. Under it
        // the stamp is up to ~100ms stale, which is free against a 1000ms
        // hold.
        if (rms >= DEFAULT_VAD.onsetRms) setVoicedAt(at)
      }
      const step = vadStep(vad, { rms, at })
      vad = step.state
      // The silence clock is *not* touched here (mesa task 1189). It used to
      // restart on every loud frame, on the reasoning that audible sound was
      // a truer "still talking" than a recognizer's guess at words — but a
      // fan, a keyboard or traffic is loud and is not the person, and in a
      // room that never falls quiet the auto-send never came. Now `send`
      // moves it once the segment comes back as words, backdated to the
      // segment's last loud frame, and `segmentOpen` tells the flush effect
      // to wait while an utterance is still being spoken.
      trackSegment()
      // Windowed **synchronously**, and before the buffer is bounded below.
      // `send` runs a microtask later at the earliest, and the VAD resets on
      // the very frame that ends an utterance — so by the time a deferred
      // window ran, `dropBefore` would already have let go of every frame the
      // sentence was made of, and the recording posted to auris would be the
      // trailing pre-roll instead of what the person said. Encoding here is
      // the one place the frames the segment names are all still in hand.
      if (step.ended !== null && cap.ctx !== null) {
        const { startedAt, endedAt } = step.ended
        const wav = wavFromFrames(frames, startedAt - PRE_ROLL_MS, endedAt, cap.ctx.sampleRate)
        // A header-only WAV is a window with nothing in it — nothing anybody
        // said, so nothing worth waking a decoder for.
        if (wav.length > 44 && !discarded()) chain.enqueue(() => send(wav, endedAt))
      }
      frames = dropBefore(frames, (vad.startedAt ?? at) - PRE_ROLL_MS)
    }

    const open = async (constraint: MediaTrackConstraints | boolean) => {
      if (!(await openPcmCapture(cap, constraint, () => running, onFrame))) return
      // Real names for the devices: a browser redacts every device *label*
      // until microphone permission has been granted, and opening the stream
      // above is what grants it — this is the capture-era version of what
      // `engine.onstart` used to trigger this from.
      listInputs()
    }

    void openInput(chosen, open, () => running)

    return () => {
      running = false
      cutRef.current = null
      setInterimNow('')
      // The meter goes quiet with the microphone. It is driven from frames
      // that have stopped arriving, so without this it would freeze at
      // whatever the last block happened to read — a bar still showing sound
      // through mesa's whole reply, which is the opposite of what shutting
      // the microphone while she speaks is meant to show.
      setLevel(0)
      // And so does the hold (mesa task 1073). The effect below drops a stale
      // stamp on its own clock, but a torn-down capture — mesa speaking, a
      // pause, a mute, the conversation ending — is not a hold running out,
      // it is the microphone closing, and the pill goes with it immediately
      // rather than a second later.
      setVoicedAt(null)
      cap.node?.port.close?.()
      cap.node?.disconnect()
      cap.source?.disconnect()
      // mesa task 961: `wantsMic` can go false with an utterance still open —
      // most often because mesa started speaking, which shuts the microphone
      // for the length of her reply. `vadStep` never gets to report that
      // utterance `ended`, because nothing feeds it another frame once this
      // cleanup runs, so `vadCut` reads the same "worth transcribing" verdict
      // off whatever state the VAD was actually left in. This has to happen
      // here, before `ctx?.close()`/the stream teardown just below: windowing
      // needs `ctx.sampleRate` to downsample by and `frames` to draw from, and
      // both are gone the moment those run. The send is enqueued on the chain
      // like every other segment, never fired directly — so it can't overtake
      // a segment already in flight — and marked `outlives` so the two
      // `!running` guards inside `send` don't discard it now that `running`
      // is already false; see `send`'s comment for why the delivery-time
      // predicate alone is still enough to keep a pause and an end from also
      // sending whatever they cut off. The listen switch is no longer one of
      // those (mesa task 1154): its press already called `cutOpen` through
      // `cutRef` and closed the chain behind the cut, so by the time this
      // cleanup runs for a mute the VAD is fresh and there is nothing left to
      // cut. `vad = initialVad()` after windowing, mirroring the reset
      // `vadStep` performs on an ordinary `ended`, is what stops this same
      // audio being windowed twice — this cleanup runs exactly once per effect
      // run, but leaving `vad` as it was would say otherwise to anything
      // reading it afterwards.
      cutOpen()
      void cap.ctx?.close()
      cap.stream?.getTracks().forEach((t) => t.stop())
      if (cap.blobUrl) URL.revokeObjectURL(cap.blobUrl)
    }
  }, [
    native,
    wantsMic,
    transcribes,
    path,
    streams,
    chosen,
    listInputs,
    markHeard,
    setInterimNow,
    setRecordingNow,
    setSegmentOpenNow,
    holdSettled,
    openInput,
  ])

  // Streaming capture (mesa task 1395): the sibling of the effect above for
  // `audio.engine = "naru-audio"`, where the microphone streams to the daemon
  // over its live socket (`/v1/audio/live` as a `role: "audio"` socket in the
  // session's conversation, naru task 2385, so its mute and speaker guard
  // apply; `liveStream.ts`, `docs/listen.md` "The live socket") instead of
  // posting segments the page's own VAD cut. The
  // daemon's VAD is authoritative, so the page runs none: it sends every
  // frame and reads the daemon's `speech` edges, `utterance`s (as `final`s)
  // and drops. It never begins the conversation's mode: `wantsMic` needs
  // `muted === false`, which only the control socket's first `state` sets,
  // so this socket always joins after it and takes its mode. Everything
  // downstream is the same as the POST path's — the microphone ladder
  // (`openInput`), the held recording (`holdSettled`), the ordered chain
  // (`chainRef`) and the silence send — so the two differ only here:
  //
  // - `speech` `active: true` opens `segmentOpen` and is a heartbeat
  //   (`markHeard`); `active: false` closes it, stamps the clock at that
  //   moment and puts a wait for its `final` on the chain (`FinalWaits`), so
  //   `hearing` — "transcribing…" and the silence send's withholding — counts
  //   segments the daemon has ended and not yet answered. A segment it drops
  //   (the speaker guard's other voice included) is answered by `dropped`.
  // - A `final` (the socket's `utterance`) is the settled text, run through `holdSettled` exactly as a
  //   posted segment's transcript is.
  // - Teardown and the listen switch send `stop` rather than cutting a
  //   segment, and put one more wait on the chain — for `done` — so the
  //   switch's flush waits behind the finals the daemon still owes, exactly
  //   as `liveDrain.ts` makes it wait behind a segment in flight. Those
  //   finals are delivered whenever they land and judged by `mayHold`, so a
  //   pause and an end drop them as they drop a cut segment today.
  // - A socket that closes any other way (the daemon dying is `error` +
  //   1011 from the proxy) stops capture and asks `GET /api/live/transcribe`
  //   again, which the proxy has already invalidated, so the unavailable
  //   banner appears; the banner's Retry, not a reconnect loop, is the way
  //   back. A daemon still ready (a 1013 backlog, a 1011 decode error) moves
  //   no dependency, so the person's listen switch is: off and on re-runs
  //   this effect and reconnects.
  useEffect(() => {
    if (
      native !== null ||
      !wantsMic ||
      transcribes === null ||
      path !== 'auris' ||
      !streams ||
      controlSession === null
    ) {
      return
    }
    const conversation = conversationKey(controlSession)
    let running = true
    const stretch = discardsRef.current!.current
    const discarded = () => discardsRef.current!.isDiscarded(stretch)
    const cap = emptyCapture()
    const chain = chainRef.current!
    const waits = new FinalWaits()
    // A run that starts while the last switch-off is still draining (mute,
    // unmute, speak before the previous stretch's `done` has landed) must not
    // hold its finals into that stretch's recording: they go on the chain,
    // behind its flush, as `liveDrain.ts` orders a posted segment.
    const behindDrain = chain.draining
    // An abnormal close with the daemon still ready (a `1013` backlog, a
    // `1011` decode error, a `1008`) changes nothing this effect depends on,
    // so it would never re-run: capture is stopped instead, and the listen
    // switch (or anything else that re-runs the effect) reconnects.
    let lost = false
    const capturing = () => running && !lost
    let batcher: FrameBatcher | null = null
    let lastLevelAt = 0
    let lastLevelValue = 0
    let segmentWasOpen = false
    const trackSegment = (open: boolean) => {
      if (open !== segmentWasOpen) {
        segmentWasOpen = open
        setSegmentOpenNow(open)
      }
    }

    const dropCapture = () => {
      if (cap.node) cap.node.port.onmessage = null
      cap.node?.disconnect()
      cap.source?.disconnect()
      void cap.ctx?.close()
      cap.stream?.getTracks().forEach((t) => t.stop())
      cap.node = null
      cap.source = null
      cap.ctx = null
      cap.stream = null
      setLevel(0)
      setVoicedAt(null)
    }

    const ws = new WebSocket(controlUrl(window.location))
    ws.binaryType = 'arraybuffer'
    // Frames captured before the handshake finishes, sent behind `start`.
    let early: ArrayBuffer[] = []
    let stopping = false
    let closedByUs = false
    let sawDone = false
    let failure: string | null = null
    let stopTimer: number | undefined
    let endStream: () => void = () => {}
    const ended = new Promise<void>((resolve) => {
      endStream = resolve
    })

    ws.onopen = () => {
      ws.send(startMessage(conversation, listenModel, listenVocabulary))
      for (const frame of early) ws.send(frame)
      early = []
      if (stopping) ws.send(STOP_MESSAGE)
    }
    ws.onmessage = (e: MessageEvent) => {
      const event = parseStreamEvent(e.data)
      if (event === null) return
      switch (event.type) {
        case 'speech':
          // After teardown the wait for `done` already covers what is owed.
          if (!running) return
          trackSegment(event.active)
          markHeard()
          if (!event.active && !discarded()) {
            const answered = waits.expect(event.at)
            chain.enqueue(() => answered)
          }
          return
        case 'final': {
          const hold = () => {
            if (!discarded()) {
              setActionError(null)
              holdSettled(event.text)
            }
          }
          if (behindDrain) chain.enqueue(async () => hold())
          else hold()
          waits.final(event.end)
          return
        }
        case 'dropped':
          waits.dropped()
          return
        case 'error':
          failure = event.message || event.code
          return
        case 'done':
          sawDone = true
          return
        default:
          return
      }
    }
    ws.onclose = (e: CloseEvent) => {
      window.clearTimeout(stopTimer)
      waits.settleAll()
      endStream()
      if (running) trackSegment(false)
      if (closeVerdict({ code: e.code, sawDone, closedByUs }) === 'reprobe') {
        const reason = failure ?? `the live audio socket closed (${e.code})`
        if (running) {
          lost = true
          dropCapture()
          setActionError(`${reason} — turn listening off and on to reconnect`)
        } else {
          setActionError(reason)
        }
        transcribeStatus().then(applyProbe, () => {})
      }
    }

    const send = (frame: ArrayBuffer) => {
      if (stopping) return
      if (ws.readyState === WebSocket.OPEN) ws.send(frame)
      else if (ws.readyState === WebSocket.CONNECTING) early.push(frame)
    }

    /**
     * The end of this run's stream: what is batched goes out, then `stop`,
     * and the chain waits for the socket to close behind the last final.
     * Called by the listen switch through `cutRef` (before it closes the
     * chain) and by the cleanup; the second call finds it done.
     */
    const finish = () => {
      if (stopping) return
      const tail = batcher?.drain() ?? null
      if (tail !== null) send(tail)
      stopping = true
      if (ws.readyState === WebSocket.CLOSING || ws.readyState === WebSocket.CLOSED) return
      if (discarded()) {
        // Nothing heard in a discarded stretch is the person's to send, so
        // there is nothing to wait for.
        closedByUs = true
        ws.close(1000)
        return
      }
      if (ws.readyState === WebSocket.OPEN) ws.send(STOP_MESSAGE)
      // (Still connecting: `onopen` sends `stop` behind `start`.)
      stopTimer = window.setTimeout(() => {
        closedByUs = true
        ws.close(1000)
      }, STOP_WAIT_MS)
      chain.enqueue(() => ended)
    }
    cutRef.current = finish

    const onFrame = (samples: Float32Array) => {
      const at = Date.now()
      const rms = frameRms(samples)
      // The POST path's meter and hearing hold, unchanged: see its `onFrame`.
      if (Math.abs(rms - lastLevelValue) > 0.03 || at - lastLevelAt > 100) {
        lastLevelValue = rms
        lastLevelAt = at
        setLevel(rms)
        if (rms >= DEFAULT_VAD.onsetRms) setVoicedAt(at)
      }
      if (cap.ctx === null) return
      batcher ??= new FrameBatcher(cap.ctx.sampleRate)
      for (const frame of batcher.push(samples)) send(frame)
    }

    const open = async (constraint: MediaTrackConstraints | boolean) => {
      if (!(await openPcmCapture(cap, constraint, capturing, onFrame))) {
        // The socket went while the microphone was still opening: close
        // whatever `openPcmCapture` left behind its last guard.
        if (running && lost) dropCapture()
        return
      }
      listInputs()
    }

    void openInput(chosen, open, capturing)

    return () => {
      running = false
      cutRef.current = null
      setInterimNow('')
      setLevel(0)
      setVoicedAt(null)
      cap.node?.port.close?.()
      cap.node?.disconnect()
      cap.source?.disconnect()
      finish()
      trackSegment(false)
      void cap.ctx?.close()
      cap.stream?.getTracks().forEach((t) => t.stop())
      if (cap.blobUrl) URL.revokeObjectURL(cap.blobUrl)
    }
  }, [
    native,
    wantsMic,
    transcribes,
    path,
    streams,
    chosen,
    listInputs,
    markHeard,
    setInterimNow,
    setSegmentOpenNow,
    holdSettled,
    openInput,
    applyProbe,
    listenModel,
    listenVocabulary,
    controlSession,
  ])

  // Barge-in (mesa task 1160): the microphone while mesa is speaking. The
  // effect above closes it for the length of every reply so she never hears
  // herself, which also means nothing the person says over her can be heard
  // — and "hold on" is exactly what a person says over her. This is a
  // second, contained capture effect gated on `wantsBargeIn`, the exact
  // complement of `wantsMic` (`shouldBargeIn` in `liveRecognition.ts`), so
  // the two never run at once and each opens the moment the other closes.
  //
  // Everything about it is narrower than the effect above, on purpose:
  //
  // - It opens its **own** stream, with `echoCancellation`,
  //   `noiseSuppression` and `autoGainControl` all set explicitly, because
  //   the room contains mesa's own voice out of the speakers. The main
  //   stream's constraints are untouched.
  // - Its VAD is `BARGE_IN_VAD` — a shorter hangover and a 3s cap — so a
  //   phrase is transcribed a beat after its last word, and a segment that
  //   runs into the cap (a long sentence, or mesa's own reply leaking
  //   through) is dropped **untranscribed** rather than cut and continued.
  // - It does **one** thing with a transcript: `isPausePhrase` →
  //   `pauseNow()`. Anything else is dropped — never held, never sent,
  //   never `markHeard`, never the level meter, never the silence clock —
  //   because nothing heard while mesa is speaking is a recording, and the
  //   whole-short-utterance rule in `livePausePhrase.ts` is what keeps a
  //   fragment of her sentence from ever matching.
  // - Its segments transcribe in order on a run-local promise, not the
  //   component's `SegmentChain`: that chain orders the *recording*, and
  //   these segments never reach it.
  // - A microphone failure here is silent. A refusal will be reported by the
  //   main effect the moment she stops speaking, and a chosen device that
  //   will not open falls back to the default once, exactly as it does there,
  //   but with nothing to say about it.
  //
  // `pauseNow` itself is what ends this effect: `silence()` clears
  // `speaking`, so `wantsBargeIn` goes false and the cleanup below runs, and
  // `paused` keeps the main effect from reopening the microphone in its
  // place.
  useEffect(() => {
    if (native !== null || !wantsBargeIn || transcribes === null || path !== 'auris') return
    let running = true
    let stream: MediaStream | null = null
    let ctx: AudioContext | null = null
    let node: AudioWorkletNode | null = null
    let source: MediaStreamAudioSourceNode | null = null
    let blobUrl: string | null = null
    let frames: CapturedFrame[] = []
    let vad = initialVad()
    let queue: Promise<void> = Promise.resolve()

    const send = async (wav: Uint8Array) => {
      try {
        const { text: raw } = await transcribeAudio(toBase64(wav))
        if (!running) return
        const text = utteranceFrom(correctVocabulary(raw, vocabRef.current))
        if (text !== null && isPausePhrase(text)) {
          interruptOnPhrase.current()
          pauseNowRef.current()
        }
      } catch {
        // Nothing to report: a segment that did not transcribe is a phrase
        // that was not heard, and the button is still there.
      }
    }

    const onFrame = (samples: Float32Array) => {
      const at = Date.now()
      frames.push({ at, samples })
      const step = vadStep(vad, { rms: frameRms(samples), at }, BARGE_IN_VAD)
      vad = step.state
      if (step.ended !== null && ctx !== null) {
        const { startedAt, endedAt } = step.ended
        // Ran into the cap: not a pause phrase, whatever it was.
        if (endedAt - startedAt < BARGE_IN_VAD.maxSegmentMs) {
          const wav = wavFromFrames(frames, startedAt - PRE_ROLL_MS, endedAt, ctx.sampleRate)
          if (wav.length > 44) queue = queue.then(() => send(wav))
        }
      }
      frames = dropBefore(frames, (vad.startedAt ?? at) - PRE_ROLL_MS)
    }

    const open = async (deviceId: string) => {
      stream = await navigator.mediaDevices.getUserMedia({
        audio: {
          echoCancellation: true,
          noiseSuppression: true,
          autoGainControl: true,
          ...(deviceId === DEFAULT_INPUT ? {} : { deviceId: { exact: deviceId } }),
        },
      })
      if (!running) {
        stream.getTracks().forEach((t) => t.stop())
        stream = null
        return
      }
      try {
        ctx = new AudioContext({ sampleRate: TARGET_SAMPLE_RATE })
      } catch {
        ctx = new AudioContext()
      }
      await ctx.resume()
      if (!running) {
        void ctx.close()
        ctx = null
        stream.getTracks().forEach((t) => t.stop())
        stream = null
        return
      }
      blobUrl = URL.createObjectURL(new Blob([PCM_WORKLET_SOURCE], { type: 'text/javascript' }))
      await ctx.audioWorklet.addModule(blobUrl)
      if (!running) return
      node = new AudioWorkletNode(ctx, 'mesa-pcm')
      source = ctx.createMediaStreamSource(stream)
      source.connect(node)
      node.port.onmessage = (e) => onFrame(applyGain(e.data as Float32Array, readGainPct()))
    }

    void (async () => {
      try {
        await open(chosen)
      } catch {
        if (!running || chosen === DEFAULT_INPUT) return
        try {
          await open(DEFAULT_INPUT)
        } catch {
          // Silent, see above.
        }
      }
    })()

    return () => {
      running = false
      // No `vadCut` here: an utterance still open when mesa stops speaking
      // was not a short phrase that ended, and the main effect is opening
      // its own microphone in this one's place.
      node?.port.close?.()
      node?.disconnect()
      source?.disconnect()
      void ctx?.close()
      stream?.getTracks().forEach((t) => t.stop())
      if (blobUrl) URL.revokeObjectURL(blobUrl)
    }
  }, [native, wantsBargeIn, transcribes, path, chosen])

  // The browser's own ears — this module's original path (mesa task 873),
  // restored rather than deleted by mesa task 956 and now the fallback for a
  // machine with no `auris` (mesa task 957): guarded on `path === 'browser'`
  // so this and the capture effect above are mutually exclusive, and built to
  // feed the exact same downstream (`heldWith`, `flushRecording`, the two send
  // boundaries) so nothing past this effect can tell which one ran. The two
  // differences that *do* show, on purpose: this path has a real interim
  // guess (`setInterimNow`, non-empty) where capture only ever has
  // "transcribing…", and `markHeard` fires on every `onresult`, interim
  // included, rather than on an audible frame — the same question, "is the
  // person still talking", answered by whatever signal this engine actually
  // gives.
  //
  // `transcribes === null` is the effect this pending-probe split exists to
  // guard: `path` above reads an unanswered probe as `'browser'` whenever
  // this browser has a recognizer, purely so the render never claims
  // "neither can listen" for that gap — but starting the recognizer on that
  // guess would open a real microphone only to tear it down a beat later
  // once the probe confirms auris is the actual answer. So this effect (and
  // the capture effect above, symmetrically) waits for `transcribes !== null`
  // on top of `path`, even though `path` alone would already have been
  // `'browser'`.
  useEffect(() => {
    if (native !== null || !wantsMic || transcribes === null || path !== 'browser') return
    const Recognizer = recognitionCtor(window as unknown as Record<string, unknown>)
    if (Recognizer === null) return
    // This effect's own run. A recognizer stopped by the cleanup below still
    // fires its `end`, and that echo must not restart the microphone the
    // cleanup just closed.
    let running = true
    let current: SpeechRecognitionLike | null = null
    // The stretch this run hears in (mesa task 1354): the `stop()` a discard
    // causes still delivers the pending sentence as a final, and that sentence
    // is exactly the one the person discarded. This engine never drains (it
    // never enqueues on the chain), so a switch-off has already flushed what
    // its stretch held and the commit has nothing left to protect here.
    const stretch = discardsRef.current!.current
    // The chosen microphone's stream, held for as long as this effect run is:
    // the engine ends and reopens by itself (the ~60s cap, a long silence),
    // and reacquiring the device on each of those would blink the browser's
    // recording indicator through a quiet stretch nothing changed in.
    //
    // It is deliberately NOT held across mesa speaking. `wantsMic` goes false
    // for the length of every reply, so this run ends and the device closes —
    // which is the promise `shouldListen` makes made visible: while mesa
    // talks, the microphone is shut, and an indicator still lit would say the
    // opposite. The cost is one `getUserMedia` per turn on the chosen-device
    // path, against a permission already granted.
    //
    // Null while the default is chosen — that path opens no device of mesa's
    // own at all.
    let stream: MediaStream | null = null

    /**
     * The track to listen through, or `undefined` for the untouched call.
     * Re-acquired when the held one is no longer live: a track can be stopped
     * from outside the page (unplugged, or claimed by another application) and
     * `start()` refuses one that is not live.
     */
    const microphone = async (): Promise<MediaStreamTrack | undefined> => {
      if (chosen === DEFAULT_INPUT) return undefined
      const media = navigator.mediaDevices
      if (!media?.getUserMedia) return undefined
      const held = stream?.getAudioTracks().find((t) => t.readyState === 'live')
      if (held) return held
      stream?.getTracks().forEach((t) => t.stop())
      stream = await media.getUserMedia({
        audio: { deviceId: { exact: chosen } },
      })
      return stream.getAudioTracks()[0]
    }

    /**
     * Start one engine, on the given track or on the browser's default.
     *
     * A `TypeError` from a track is this browser saying it has no such
     * argument (Safari, and Chromium before 135). That is not a failure to
     * report — nothing was opened and nothing was lost — it is the answer to a
     * question mesa could not ask any other way: stop offering the chooser and
     * listen exactly as mesa always did.
     */
    const startWith = (engine: SpeechRecognitionLike, track?: MediaStreamTrack) => {
      try {
        // Two calls rather than one with an optional argument: Chrome's
        // `start(undefined)` is a `TypeError`, not an omitted argument, so
        // forwarding a `track` that happens to be undefined would break the
        // default path — the one path that has to keep working everywhere.
        if (track === undefined) engine.start()
        else engine.start(track)
      } catch (err: unknown) {
        if (track !== undefined) {
          // A `TypeError` is this browser saying it has no such argument; a
          // track that ended between the liveness check and this call is the
          // other way here. Either way the engine did not start and the
          // default still would, so fall back to it rather than leaving the
          // conversation deaf until something else moves.
          if (err instanceof TypeError) setRoutes(false)
          else setRefusedInput(chosen)
          startWith(engine)
          return
        }
        // A refused start fires no `start` and no `end`, so nothing here will
        // reopen it — say so rather than going quiet, and let the next change
        // of the answer (mesa's next reply ending, most likely) try again.
        if (running) setActionError(err instanceof Error ? err.message : String(err))
      }
    }

    const open = () => {
      const engine = new Recognizer()
      current = engine
      // How far this engine's own results list has been consumed. Per engine:
      // a restart is a new list, starting again at zero.
      let settled = 0
      // Continuous so a pause is a sentence rather than the end of listening,
      // interim so the person can see they are being heard.
      engine.continuous = true
      engine.interimResults = true
      engine.onresult = (event) => {
        if (discardsRef.current!.isDiscarded(stretch)) return
        // Every result restarts the silence wait, interim or settled alike —
        // a pause the person fills back in mid-sentence must not be read as
        // them having finished (mesa task 917).
        markHeard()
        const heard = readResults(Math.max(event.resultIndex, settled), event.results)
        settled = heard.settledThrough
        // Corrected before either half is used anywhere else (mesa task 922):
        // the interim matters too, since `heldFlush` can send it as the tail
        // of a turn, and a preview showing the mishearing would be corrected
        // out from under the person the moment they stopped talking.
        const final = correctVocabulary(heard.final, vocabRef.current)
        const interim = correctVocabulary(heard.interim, vocabRef.current)
        if (running) setInterimNow(interim)
        const text = utteranceFrom(final)
        if (text === null) return
        // Not guarded on `running`: `stop()` below delivers whatever was
        // pending as a final, and that is the sentence the person was still
        // finishing as mesa began to speak — heard before the audio started,
        // so it is theirs, not an echo, and it belongs in the recording. Three
        // stops *do* drop it, and for the same reason: it is not part of any
        // recording that will be sent. The conversation ending is one. A
        // **pause** is the other (task 882) — the person pressed a button that
        // means "hear nothing from me", and the pending sentence is exactly
        // what they were saying when they pressed it. `setPausedNow(true)`
        // runs before this effect's cleanup calls `stop()`, so the ref is
        // already true by the time that final arrives. A **mute** is the third,
        // and all but never a loss: the press already flushed the recording
        // with this very sentence's preview on the end of it (`heldFlush`), so
        // taking the late final too would say it twice. The exception is a
        // mute landing in the gap between mesa starting to speak — which
        // clears the preview on its way past — and the stop that gap caused
        // delivering the final. That sentence goes; it is the same sentence the
        // pre-889 page dropped on a mute, and closing it would mean holding a
        // preview mesa is already talking over. (Mesa task 1154's drain is the
        // auris path's: this engine never enqueues on the chain, so `mayHold`
        // reads `draining` as false here and the verdict is unchanged.)
        if (running) {
          // The preview is cleared here rather than waiting for the next
          // event: the words it showed have just been recorded, and leaving
          // them under the box would read as a second sentence still coming.
          setInterimNow('')
        }
        // A spoken "hold on" is the Pause button, not a sentence for the
        // agent (mesa task 1160) — the auris path's rule, applied to this
        // engine's finals, with the same delivery-time gate: `stop()` can
        // deliver this final after End, and a pause written then would start
        // the next conversation paused. Only while listening: this engine is
        // torn down for the length of every reply, so there is no barge-in
        // here.
        if (isPausePhrase(text)) {
          if (armed.current.live && !pausedRef.current) {
            interruptOnPhrase.current()
            pauseNowRef.current()
          }
          return
        }
        if (
          mayHold({
            live: armed.current.live,
            paused: pausedRef.current,
            muted: mutedRef.current,
            draining: false,
          })
        ) {
          // Held, not posted (task 889): the recording is one turn, and the
          // person's own switch is what ends it. `flush` is only the cap.
          const grown = heldWith(recordingRef.current, text)
          setRecordingNow(grown.held)
          if (grown.flush !== null) spillRef.current(grown.flush)
        }
      }
      engine.onerror = (event) => {
        if (!running) return
        if (!isBlockingError(event.error)) return
        // Not an error the conversation recovers from: say so once, in the
        // status line, and leave the typed box as the way in.
        setBlocked(true)
        setActionError(`the microphone is unavailable (${event.error})`)
        // And send what it did hear (task 889). A refusal withdraws the listen
        // button — `blocked` is one of its four conditions — so the recording
        // would otherwise sit on screen with no control left to deliver it.
        // The microphone dying mid-sentence is the everyday case: another
        // application takes the device, or the permission is revoked from the
        // omnibox.
        flushRef.current()
      }
      engine.onend = () => {
        if (!running) return
        setInterimNow('')
        // The browser ends recognition by itself — after about a minute, and
        // on a long enough silence — and reports it as an ordinary end. So the
        // question is asked again rather than retried: as long as the
        // conversation still wants the microphone, open a new one.
        if (wants.current) open()
      }
      // Real names for the devices: permission is granted by the time an
      // engine starts, so this is when the numbered placeholders resolve.
      engine.onstart = listInputs
      microphone()
        .then((track) => {
          if (running) {
            startWith(engine, track)
            return
          }
          // The conversation stopped while the device was still opening. The
          // cleanup below already ran, at a moment when there was no stream to
          // close, so closing it is this branch's job — a track nothing will
          // ever listen to leaves the browser's recording indicator lit with
          // nobody on the other end of it.
          stream?.getTracks().forEach((t) => t.stop())
          stream = null
        })
        .catch((err: unknown) => {
          if (!running) return
          // The named device is gone, or the permission behind it was refused.
          // Listen through the default rather than not at all — a conversation
          // that hears nothing is worse than one that hears the wrong
          // microphone — and say which it is, because the chooser above will
          // still be showing the device that is not being used.
          setActionError(
            `that microphone is unavailable (${
              err instanceof Error ? err.message : String(err)
            }) — listening through the default`,
          )
          // Asked once. A device that is gone drops out of `inputs` on its own
          // and needs nothing; one that is still listed and still refuses —
          // another application has it — would otherwise be asked again at
          // every reply, for ever, with the same failure and the same line.
          setRefusedInput(chosen)
          startWith(engine)
        })
    }
    open()

    return () => {
      running = false
      // The preview goes; the recording does not. This cleanup runs every time
      // mesa starts speaking, and a recording that emptied itself for the
      // length of each of her replies would keep almost nothing (task 889).
      setInterimNow('')
      current?.stop()
      stream?.getTracks().forEach((t) => t.stop())
    }
  }, [native, wantsMic, transcribes, path, chosen, listInputs, markHeard, setInterimNow, setRecordingNow])

  // The run: the oldest mesa turn nobody has played, one at a time. A turn that
  // navigates moves the browser when it is *reached*, whether or not it also
  // speaks — the order of the conversation is the order of the turns.
  function run() {
    const ctx = clock.current
    // Paused: the whole run stops, not just the audio. A turn that navigated
    // or folded the sidebars while the person had stepped out would be the
    // conversation driving a browser nobody is listening to — and the turns
    // are still there, so Resume performs them in order rather than losing
    // them.
    if (pausedRef.current) return
    // No press on this browser yet: the conversation may be live elsewhere, but
    // nothing here may sound or navigate without a gesture behind it.
    if (ctx === null || sounding.current !== null) return
    // The whole pending list, not just its head: a page that may not speak
    // still walks past the turns it cannot say, to perform what they do to
    // the browser (mesa task 1267).
    for (const turn of pendingTurns(held.current, handled.current)) {
      // What the turn does to the page — once per browser, speaker or not,
      // and remembered in its own set so a page that skips the words neither
      // re-navigates on the next poll nor loses the right to say them later.
      if (actsOn(turn, performed.current)) {
        performed.current.add(turn.id)
        const target = navigateTarget(turn)
        if (target !== null) dockRef.current?.reveal('main')
        if (target !== null && window.location.hash !== target) {
          // eslint-disable-next-line react-hooks/immutability -- `run()` never executes during render: it is called only from effects and event-handler callbacks (`pump.current`/`ended.current`, a claim/press handler). Pre-existing, unrelated to mesa task 1449 — that task's own fix (reading `sounding` via `speaking` state rather than the ref) is what let the compiler's analysis reach this far into the component for the first time.
          window.location.hash = target
        }
        const sidebars = sidebarsIntent(turn)
        // Idempotent by construction: App holds the flags, so asking twice for
        // the state they are already in changes nothing.
        if (sidebars !== null) onSidebars(sidebars === 'collapse')
      }
      if (spokenText(turn) === null) {
        // A pure navigate turn: it has already done its work. Taken in hand
        // and stamped by every browser that reaches it, exactly as before —
        // the stamp is idempotent server-side.
        handled.current.add(turn.id)
        markPlayed(turn.id)
        continue
      }
      const verdict = spokenTurnVerdict(
        turn,
        session?.speaker ?? null,
        client,
        speechMutedRef.current,
      )
      if (verdict === 'leave') {
        // Another browser holds the voice. This page takes the turn in hand
        // for *nothing* — it stays on the pending list, so the speaker says
        // it, and if that browser is closed mid-sentence and its claim goes
        // stale, this page can still pick the turn up rather than the
        // conversation going quiet.
        continue
      }
      handled.current.add(turn.id)
      if (verdict === 'read') {
        // Speech muted (mesa task 1327): the words are on screen, so the turn
        // is heard as it lands — stamped now, never queued for unmute.
        // Counted as captioned too (naru task 2397): the poll's `after=`
        // cursor never re-sends this row, so its `played_at` never reaches the
        // held copy, and after unmuting `captionHeld` would blank it for good.
        setCaptionedIds((prev) => new Set(prev).add(turn.id))
        markPlayed(turn.id)
        continue
      }
      speak(turn.id, ctx)
      return
    }
  }

  // The end of a turn: stamp it, then whatever is next. An end for a turn the
  // player has already left is an echo — a media event and the watcher below
  // can both arrive for the same turn, and advancing twice would cut the turn
  // after it short.
  //
  // A replay (mesa task 1449) ends here too — it is on the same player,
  // sounding exactly like a live turn — but it is this browser re-hearing
  // something already said, not the conversation advancing: it must never
  // stamp `played_at` (the turn may already carry one) and never enter
  // `handled`/`performed`, which it never did on the way in either. `run()`
  // still runs after, so whatever queued behind the replay is picked up.
  function turnEnded(id: number) {
    if (sounding.current !== id) return
    sounding.current = null
    setSpeaking(false)
    setCaptionId(null)
    if (replaying.current === id) setReplaying(null)
    else markPlayed(id)
    run()
  }

  useEffect(() => {
    pump.current = run
    ended.current = turnEnded
    judge.current = judgeWatchdog
  })

  // New turns are spoken as they land, and a turn whose row has gone — the
  // transcript reset under a new session — counts as one that ended, so the
  // run moves on rather than wedging on it.
  useEffect(() => {
    const id = sounding.current
    if (id !== null && !turns.some((t) => t.id === id)) ended.current(id)
    pump.current()
  }, [turns])

  // The caption clock (mesa task 1555), sampled ten times a second and only
  // written when a new word is reached. On the element path it is the
  // element's own `currentTime`/`duration` (a chunked body reports no finite
  // duration, which `captionFraction` estimates from the text); on the decode
  // path it is the stream's playhead, whose total is never known up front.
  useEffect(() => {
    if (captionId === null) return
    const tick = () => {
      const turn = held.current.find((t) => t.id === captionId)
      if (turn === undefined) return
      const stream = decoded.current
      const el = player.current
      const elapsed = stream !== null ? stream.elapsed() : (el?.currentTime ?? null)
      const duration = stream !== null ? null : (el?.duration ?? null)
      setCaptionChars(captionLength(turn.text, captionFraction(elapsed, duration, turn.text, stream?.speed ?? 1)))
    }
    const timer = window.setInterval(tick, 100)
    return () => window.clearInterval(timer)
  }, [captionId])

  // A conversation that has ended stops speaking. Edge-triggered on the status,
  // not derived: a stop touches the element and the stream, which is not
  // something to do while rendering.
  const wasLive = useRef(live)
  useEffect(() => {
    if (wasLive.current && !live) {
      silence()
      // Pause is about a conversation that is still running, so it does not
      // outlive one: the next `Go live` starts talking rather than starting
      // paused with no control on screen to say why.
      setPausedNow(false)
      setAmbientNow(false)
      // Nor does a muted voice (mesa task 1327), for the same reason.
      setSpeechMutedNow(false)
      // Nor a replay (mesa task 1449) — `silence()` above already stopped the
      // audio, this just clears the button.
      setReplaying(null)
      // Nor does a recording (task 889): it was said to a conversation that no
      // longer exists, and nothing will ever send it.
      setRecordingNow('')
      setInterimNow('')
    }
    wasLive.current = live
  }, [
    live,
    silence,
    setPausedNow,
    setAmbientNow,
    setSpeechMutedNow,
    setReplaying,
    setRecordingNow,
    setInterimNow,
  ])

  // The header never unmounts, but strict-mode remounts in dev do pass here:
  // drop the body still arriving. The clock is *kept*: the one <audio> element
  // may be routed through it (`speechTap.tapElement`, irreversible), so a closed
  // or replaced context would leave that element — the voice — silent for good.
  useEffect(
    () => () => {
      releasePlayer()
    },
    [releasePlayer],
  )

  // ---- where the person is ----

  // The agent reads this to know what the person is looking at, in two halves:
  // which page (the route) and what is in focus on it (the context, published
  // up from the page through `liveContext.ts` — the hub is mounted in the
  // header for the life of the app and the pages are deep under it, so a page
  // cannot report for itself). Ambient, like the inbox's read mark: a failure —
  // no live session, most often — is forgotten rather than shown.
  //
  // One shared *trailing* debounce over the combined report, deliberately.
  // Context changes far faster than the route does — a selection moving, a
  // file tab switching, a caret crossing a line — and this is telemetry the
  // agent reads when it is asked a question, not a command anything is waiting
  // on. A route change rides in the same window rather than jumping the queue
  // because the two are *one* report: reporting them separately would mean two
  // writes that can disagree about which page a focus is on, and a page that
  // lands a fifth of a second late is still there long before the person has
  // finished saying the sentence that follows it. The window box (task 895)
  // is the third member on exactly that argument: it says which desktop
  // window the route and the focus are showing in, so the agent can take a
  // picture of the page it is being told about.
  const reportTimer = useRef<number | null>(null)
  const reported = useRef<{
    route: string
    context: LiveContext | null
    window: LiveWindow | null
    view: string
    ambient: boolean | undefined
    at: number
  } | null>(null)
  // The claim as the last poll read it, for the dedupe below to consult
  // without `reportRoute` being rebuilt — and its poll restarted — every time
  // the session object is.
  const speakerRef = useRef<string | null>(null)
  useEffect(() => {
    speakerRef.current = session?.speaker ?? null
  }, [session?.speaker])
  // The host's verdict for the report, read at send time through a ref for the
  // same reason (`undefined` = a plain browser, key omitted).
  const ambientReportRef = useRef<boolean | undefined>(undefined)
  useEffect(() => {
    ambientReportRef.current = reportedAmbient(native !== null, live, unlocked, ambientState)
  }, [native, live, unlocked, ambientState])
  const reportRoute = useCallback(() => {
    if (reportTimer.current !== null) window.clearTimeout(reportTimer.current)
    reportTimer.current = window.setTimeout(() => {
      reportTimer.current = null
      const route = window.location.hash || '#/'
      // `#/live` is a verb, not a place (see the intercept below) — reporting
      // that hash would record a page that no longer exists.
      if (route === '#/live') return
      if (!route.startsWith('#/') || route.length > 200) return
      // Read the focus *now* rather than closing over what it was when the
      // report was scheduled: the whole point of waiting is to send the
      // settled value, not the one that started the flurry.
      const context = currentContext()
      const box = windowBox(window)
      const view = viewNow.current()
      const ambientReport = ambientReportRef.current
      const last = reported.current
      if (
        last !== null &&
        last.ambient === ambientReport &&
        !needsHostRefresh(ambientReport !== undefined, last.at, Date.now()) &&
        last.route === route &&
        sameContext(last.context, context) &&
        sameBox(last.window, box) &&
        last.view === view &&
        // …unless this page holds the voice: the report is the only thing
        // that refreshes the claim, and a still page must not let it lapse.
        !needsSpeakerRefresh(speakerRef.current, client, last.at, Date.now())
      ) {
        return
      }
      // Remembered only once it landed, so a failed report is retried by the
      // next trigger rather than being treated as already told.
      reportLiveRoute(route, context, box, client, view === '' ? null : view, ambientReport)
        .then(() => {
          reported.current = {
            route,
            context,
            window: box,
            view,
            ambient: ambientReport,
            at: Date.now(),
          }
        })
        .catch(() => {})
    }, REPORT_DEBOUNCE_MS)
  }, [client])
  useEffect(() => {
    reportRoute()
    window.addEventListener('hashchange', reportRoute)
    // A change of focus on the page already open is the fourth trigger: same
    // route, different answer to "what is this?".
    const offContext = subscribeContext(reportRoute)
    // So is the page learning it is on an old build: the view line says so.
    const offStale = subscribeStale(reportRoute)
    return () => {
      window.removeEventListener('hashchange', reportRoute)
      offContext()
      offStale()
      if (reportTimer.current !== null) window.clearTimeout(reportTimer.current)
    }
  }, [reportRoute])
  // Going live is the other moment this matters: the session that just started
  // has no idea where its person already is.
  //
  // And while it is live, a slow sample on the poll's own cadence — because a
  // window that has **moved** announces itself to nobody. A resize fires
  // `resize`; dragging a window across the desktop fires no DOM event at all,
  // there being none to fire, so the only way to notice it is to look. Looking
  // costs nothing: the sample is four properties the browser already has, and
  // the dedupe above swallows every tick where the box is where it was, so a
  // window nobody touched posts nothing — unless it holds the voice, when it
  // re-reports every `SPEAKER_REFRESH_MS` (~4 s), since that report is what
  // keeps its claim from reading back as `null` after ten seconds.
  useEffect(() => {
    if (!live) return
    reportRoute()
    const timer = window.setInterval(reportRoute, POLL_MS)
    return () => window.clearInterval(timer)
  }, [live, reportRoute])
  // The host's ambient verdict changing is a trigger too: `naru live status`
  // and the request's clearing should see the switch promptly.
  const ambientReportKey = reportedAmbient(native !== null, live, unlocked, ambientState)
  useEffect(() => {
    if (ambientReportKey !== undefined) reportRoute()
  }, [ambientReportKey, reportRoute])

  // The agent's pending ambient request (`naru live ambient on|off`): acted on
  // once per seq. An `on` waits until the run has nothing sounding or pending
  // (so a `--say` line is heard first), or `AMBIENT_SAY_GRACE_MS` after this
  // page first saw it.
  const ambientSeen = useRef<{ key: string; at: number } | null>(null)
  const ambientActed = useRef<{ sid: number; seq: number } | null>(null)
  const ambientReq = session?.ambient_request ?? null
  const ambientSeq = session?.ambient_request_seq ?? 0
  const ambientSid = session?.id ?? null
  useEffect(() => {
    if (ambientSid === null || ambientReq === null) return
    const key = `${ambientSid}:${ambientSeq}`
    if (ambientSeen.current?.key !== key) ambientSeen.current = { key, at: Date.now() }
    const tick = () => {
      const acted = ambientActed.current
      const step = ambientRequestStep({
        hostPresent: native !== null,
        live,
        joined: unlocked,
        ambient: ambientRef.current,
        request: ambientReq,
        seq: ambientSeq,
        actedSeq: acted !== null && acted.sid === ambientSid ? acted.seq : null,
        runIdle:
          sounding.current === null && pendingTurns(held.current, handled.current).length === 0,
        firstSeenAt: ambientSeen.current?.at ?? null,
        now: Date.now(),
      })
      if (step === null) return false
      ambientActed.current = { sid: ambientSid, seq: ambientSeq }
      if (step.on) {
        setAmbientNow(true)
        pauseNowRef.current()
      }
      native?.post({ type: 'ambient', on: step.on })
      return true
    }
    if (tick()) return
    const timer = window.setInterval(() => {
      if (tick()) window.clearInterval(timer)
    }, 500)
    return () => window.clearInterval(timer)
  }, [ambientSid, ambientReq, ambientSeq, native, live, unlocked, ambientState, setAmbientNow])

  // The driver's model for the head (mesa task 1565): the agents endpoint's
  // session for this conversation's job, polled on the same cadence while live.
  // Absent when `claude` lists no such job; effort is not reachable from here.
  const [driver, setDriver] = useState<{ id: string; model: string | null } | null>(null)
  const driverId = session?.agent_id ?? null
  useEffect(() => {
    if (!live || driverId === null) return
    let cancelled = false
    const look = () => {
      listAllAgents()
        .then((all) => {
          if (!cancelled)
            setDriver({ id: driverId, model: all.find((a) => a.id === driverId)?.model ?? null })
        })
        .catch(() => {})
    }
    look()
    const timer = window.setInterval(look, 10_000)
    return () => {
      cancelled = true
      window.clearInterval(timer)
    }
  }, [live, driverId])
  const driverModel = driver !== null && driver.id === driverId ? driver.model : null

  // `#/live` was the conversation's page (task 855); it is a verb now: the
  // agent's `navigate '#/live'` and the command palette both still land here,
  // and it opens the panel rather than a route — the hash is put back to
  // wherever the person last was, so the router underneath never shows an
  // empty page for it.
  const before = useRef('#/')
  useEffect(() => {
    const intercept = () => {
      const hash = window.location.hash
      if (hash === '#/live') {
        setOpen(true)
        // `replace`, not an assignment: the put-back must overwrite the
        // `#/live` history entry, or Back lands on it, the intercept fires
        // again and the person is trapped bouncing forward for ever.
        window.location.replace(before.current)
        return
      }
      if (hash !== '') before.current = hash
    }
    intercept()
    window.addEventListener('hashchange', intercept)
    return () => window.removeEventListener('hashchange', intercept)
  }, [setOpen])

  // ---- the press ----

  const controls = liveControls(session, pending, unlocked, paused, agentEnded)

  // Drag-resize (mesa task 1144): the handle is on the panel's left edge and
  // the panel sits at the right of `.shell-body`'s row — with the agents
  // sidebar possibly to its right, since App renders the live slot just
  // before `<AgentSidebar>` — so the new width is the distance from the
  // pointer to the panel's *own* right edge, never the viewport's. The
  // ceiling is what is left of the row between `main`'s left edge and that
  // same right edge once `main` keeps its floor, which also subtracts the
  // agents panel's width for free. Listeners live on `document`, not the
  // handle, so the drag keeps tracking when the pointer outruns it
  // (`AgentSidebar`'s own splitter, and its reason).
  //
  // One handle, two stored widths (mesa task 1447): which one a drag edits is
  // read off `boardExpandedRef` at every move rather than decided once at
  // `mousedown`, so a fold that happens to land mid-drag (it cannot from the
  // mouse alone, but a keyboard fold could) still ends up saved against the
  // section that is actually showing when the mouse comes up.
  useEffect(() => {
    if (!resizing) return
    const onMove = (e: MouseEvent) => {
      const aside = asideRef.current
      if (aside === null) return
      const right = aside.getBoundingClientRect().right
      const mainLeft = document.querySelector('main')?.getBoundingClientRect().left ?? 0
      const ceiling = right - mainLeft - mainFloor(mainIsCollapsed(), MIN_MAIN_WIDTH)
      if (boardExpandedRef.current) {
        const next = clampLiveBoardWidth(right - e.clientX, ceiling)
        panelWidthRef.current = next
        setPanelWidth(next)
      } else {
        const next = clampLiveSidebarWidth(right - e.clientX, ceiling)
        chatWidthRef.current = next
        setChatWidth(next)
      }
    }
    const onUp = () => {
      setResizing(false)
      // Stored on release rather than per frame: a drag is one decision, and
      // localStorage is synchronous.
      if (boardExpandedRef.current) {
        if (panelWidthRef.current !== null) saveLiveBoardWidth(panelWidthRef.current)
      } else if (chatWidthRef.current !== null) {
        saveLiveSidebarWidth(chatWidthRef.current)
      }
    }
    document.addEventListener('mousemove', onMove)
    document.addEventListener('mouseup', onUp)
    document.body.classList.add('live-sidebar-resizing')
    return () => {
      document.removeEventListener('mousemove', onMove)
      document.removeEventListener('mouseup', onUp)
      document.body.classList.remove('live-sidebar-resizing')
    }
  }, [resizing])

  // The divider between the two sections, when both are showing — a second,
  // independent drag on the same `document` pattern, along whichever axis the
  // arrangement *actually renders* on (`effectiveArrangement`, not the stored
  // `layout.arrangement`: the phone tier's CSS forces a column regardless of
  // what is stored, and dragging by the stored axis there read the pointer
  // sideways against a divider that was drawn running the other way). Frozen
  // ink locks it, exactly as it locks the board section's own controls: a
  // ratio change while it is held is a resize the strokes must not see.
  useEffect(() => {
    if (!ratioResizing) return
    const onMove = (e: MouseEvent) => {
      const el = sectionsRef.current
      if (el === null) return
      const box = el.getBoundingClientRect()
      const fraction =
        effectiveArrangement === 'side'
          ? (e.clientX - box.left) / box.width
          : (e.clientY - box.top) / box.height
      const next = dividerToRatio(fraction, swappedRef.current)
      ratioRef.current = next
      setLayout((l) => ({ ...l, ratio: next }))
    }
    const onUp = () => {
      setRatioResizing(false)
      saveLiveLayoutRatio(ratioRef.current)
    }
    document.addEventListener('mousemove', onMove)
    document.addEventListener('mouseup', onUp)
    document.body.classList.add('live-panel-ratio-resizing')
    return () => {
      document.removeEventListener('mousemove', onMove)
      document.removeEventListener('mouseup', onUp)
      document.body.classList.remove('live-panel-ratio-resizing')
    }
  }, [ratioResizing, effectiveArrangement])

  function act(button: LiveButton, acceptOffer = false) {
    if (button.disabled) return
    if (button.action === 'restart') {
      // Naru task 2263: a new agent on the same session; no audio gesture.
      setPending('start')
      setActionError(null)
      restartLiveAgent()
        .then(() => refetch(), (err: unknown) => {
          setActionError(err instanceof Error ? err.message : String(err))
        })
        .finally(() => setPending(null))
      return
    }
    if (button.action === 'detach') {
      // Naru task 2013: step this browser out; the session and agent stay live.
      attachPress.current++
      silence()
      setReplaying(null)
      setUnlocked(false)
      setPaused(false)
      setActionError(null)
      // Free the voice now so `speaker` reads null and no refresh re-pins it.
      leaveLiveSpeaker(client).catch(() => {})
      try {
        localStorage.removeItem('naru-live-attached')
      } catch {
        /* storage may be unavailable */
      }
      return
    }
    // Unlock the element and the clock from inside the gesture whether or not
    // this press turns out to need them: every turn after this one is spoken
    // without a click behind it, and the failure that says the clock is needed
    // arrives from the element long afterwards.
    clock.current ??= new AudioContext()
    void clock.current.resume()
    void player.current?.load()
    setUnlocked(true)
    setActionError(null)
    try {
      localStorage.setItem('naru-live-attached', '1')
    } catch {
      /* storage may be unavailable */
    }
    if (button.action === 'listen') {
      // Joining used to call nothing at all: the press *was* the whole point,
      // and the run can start on whatever the conversation has already said.
      // As of mesa task 1267 it makes exactly one call — the claim on the
      // voice, since "listen here" is precisely what this press means.
      //
      // Naru task 2285: first re-read the transcript from the top. The poll's
      // `after=` cursor never re-sends a turn, so a turn another browser spoke
      // while this one was detached is still held with `played_at` null — and
      // claiming the voice would have this page say all of them again. The
      // claim waits for the stamps to land, so no poll can hand this page the
      // voice over the stale copies.
      const press = ++attachPress.current
      void (async () => {
        const sid = shown.current
        const stop = cursor.current
        let after: number | undefined
        let fetched: LiveTurn[] = []
        for (;;) {
          const page = await getLive(after)
          if ((page.session?.id ?? null) !== sid || page.turns.length === 0) break
          fetched = fetched.concat(page.turns)
          after = advanceCursor(after ?? null, page.turns) ?? undefined
          if (stop === null || (after !== undefined && after >= stop)) break
        }
        if (fetched.length === 0 || shown.current !== sid) return
        held.current = landStamps(held.current, fetched)
        setTurns((ts) => landStamps(ts, fetched))
      })()
        // Fails open: a failed re-read still attaches, since a page that
        // cannot join is worse than a repeated sentence.
        .catch(() => {})
        .finally(() => {
          // Detached (or pressed again) while the re-read was in flight.
          if (attachPress.current !== press) return
          claimVoice()
          pump.current()
        })
      setOpen(true)
      return
    }
    // A failed start leaves no session behind (the server ends the one it
    // opened), so nothing in the header would say what went wrong — the error
    // lives in the panel's status line, and the panel opens to show it.
    const failed = (err: unknown) => {
      setActionError(err instanceof Error ? err.message : String(err))
      setOpen(true)
    }
    if (button.action === 'start') {
      setPending('start')
      // Going live is what the panel is for, so the press that starts a
      // conversation surfaces it (mesa task 1144) rather than leaving it a
      // second click away behind the toggle. Joining, above, does the same.
      setOpen(true)
      startLive(undefined, acceptOffer)
        .then(() => {
          // There is a session to claim only now, and the press that starts a
          // conversation is also the one that says it should be heard here.
          claimVoice()
          return refetch()
        }, failed)
        .finally(() => setPending(null))
      return
    }
    setPending('stop')
    silence()
    // Ending the session is a hard stop, and it must not leave `replaying`
    // behind: `silence()` doesn't clear it (mesa task 1449's callers each
    // handle it their own way), and a `replaying` id left set after a
    // failed `stopLive()` would force `liveSounding` false and let a later
    // replay press pass `startReplay`'s live-turn guard.
    setReplaying(null)
    stopLive().then(() => refetch(), failed).finally(() => setPending(null))
  }

  useEffect(() => {
    // Not while a press is in flight ('Ending…' is disabled; so is the chord).
    joinRef.current = () => {
      if (pending === null) act({ label: 'Listen', action: 'listen', disabled: false })
    }
  })

  // Naru task 2013: a reload remembers this browser was attached and
  // reattaches to the running session once it loads. The AudioContext may
  // start suspended under an autoplay policy; then the Attach button is the
  // gesture, exactly as before.
  const autoAttached = useRef(false)
  useEffect(() => {
    if (autoAttached.current || !isLive(session)) return
    autoAttached.current = true
    let was = false
    try {
      was = localStorage.getItem('naru-live-attached') === '1'
    } catch {
      /* storage may be unavailable */
    }
    if (was && !unlocked) joinRef.current()
  })

  /**
   * Stepping out of the conversation, and back in (mesa task 882).
   *
   * Deliberately not part of `act`: this calls no route, spends no gesture and
   * touches neither `unlocked` nor the session. Pausing silences whatever was
   * sounding — the same `silence()` ending a conversation uses — after handing
   * the turn it cut off back to the run (mesa task 1161). Resuming just starts
   * the run, which says that sentence again from its start and then catches up
   * on everything that landed in the meantime, in order.
   */
  function togglePause(button: LiveButton) {
    if (button.action === 'pause') {
      pauseNow()
      return
    }
    setPausedNow(false)
    // Stepping back in is a press like Listen, and means the same thing:
    // speak here again (mesa task 1267). A pause gives the claim up only by
    // letting it go stale, which is what frees a browser that never comes
    // back.
    claimVoice()
    pump.current()
  }

  /**
   * Muting Naru's voice on this browser, and back (mesa task 1327). Route-free
   * like `togglePause`, but where a pause hands the sentence it cut off back
   * to the run, muting counts it as heard: the turn is already in `handled`,
   * so it is stamped here and the run goes on reading whatever else is
   * pending. Unmuting touches nothing — the backlog was read as it landed, and
   * only turns arriving after this are spoken.
   *
   * A replay (mesa task 1449) sounding at the press is the one exception: it
   * was never counted as heard on the way in, so muting must not stamp it
   * either — the button just goes quiet, same as a second press on it would.
   */
  function toggleSpeechMuted() {
    const next = !speechMutedRef.current
    setSpeechMutedNow(next)
    if (!next) return
    const cut = sounding.current
    const cutReplay = replaying.current !== null
    silence()
    if (cutReplay) setReplaying(null)
    else if (cut !== null) markPlayed(cut)
    pump.current()
  }

  /**
   * A pasted image, converted to a PNG data URL (mesa task 1475) — the
   * server only ever writes PNGs. `image/png` is read back as-is; anything
   * else goes through a canvas, mirroring `LiveBoardPanel.tsx`'s own flatten.
   * Not exported for a vitest spec: jsdom has no canvas, the same reason
   * `liveInk.ts`'s flatten lives in the panel rather than in a pure module.
   */
  async function pngDataUrlFromImageFile(file: File): Promise<string> {
    if (file.type === 'image/png') {
      return await new Promise<string>((resolve, reject) => {
        const reader = new FileReader()
        reader.onload = () => resolve(reader.result as string)
        reader.onerror = () => reject(reader.error ?? new Error('could not read the image'))
        reader.readAsDataURL(file)
      })
    }
    const bitmap = await createImageBitmap(file)
    const canvas = document.createElement('canvas')
    canvas.width = bitmap.width
    canvas.height = bitmap.height
    const ctx = canvas.getContext('2d')
    if (!ctx) throw new Error('canvas unavailable')
    ctx.drawImage(bitmap, 0, 0)
    return canvas.toDataURL('image/png')
  }

  /** Stages a pasted image for the next turn (mesa task 1475), replacing
   *  whatever was staged before it. A failed conversion is reported like any
   *  other action error rather than silently dropping the paste. */
  async function stagePastedImage(file: File) {
    try {
      const previewUrl = await pngDataUrlFromImageFile(file)
      const png_base64 = previewUrl.slice(previewUrl.indexOf(',') + 1)
      setPastedImage({ png_base64, previewUrl })
    } catch {
      setActionError('could not read the pasted image')
      setOpen(true)
    }
  }

  function send() {
    // `draftRef` is the draft's authoritative value — `updateDraft` writes it
    // alongside the render state — so it is what `post` and this function's
    // own clearing below both read.
    const text = draftRef.current.trim()
    // A turn carrying a pasted image may say nothing at all — the picture is
    // the content (mesa task 1475).
    if ((text === '' && pastedImageRef.current === null) || !live) return
    // Speech held or on its way: Enter holds (mesa task 1351). The box stays
    // put to ride on the end of the recording at its own boundary, and the
    // silence wait restarts so a timer about to fire does not leave it behind.
    // In draft mode the boundary only adds to the box, so there is nothing
    // for Enter to wait for: the box goes now, and speech still pending lands
    // in the emptied box after it.
    if (
      autoSendRef.current &&
      enterHoldsForRecording({
        recording: recordingRef.current,
        interim: interimRef.current,
        outstanding: chainRef.current?.outstanding ?? 0,
      })
    ) {
      if (recognizes) markHeard()
      return
    }
    updateDraft('')
    post(text)
  }

  /**
   * Chime and arm the thinking cue (mesa task 1620). Called from a promise
   * callback, so it reads the live state through refs. Once per utterance: a
   * recording flushed as several posts arms on its carrier piece, or on any
   * piece while the cue is not yet armed. Not while Naru is speaking or the
   * page is paused — the cue would start over speech or a silenced page.
   */
  function armThinking(carriesMedia: boolean) {
    const ctx = clock.current
    if (ctx === null || ctx.state !== 'running') return
    if (speakingRef.current || pausedRef.current) return
    if (thinkingRef.current.armed && !carriesMedia) return
    thinkingCue.current ??= createThinkingCue(ctx)
    thinkingCue.current.chime()
    setThinking(armedState(held.current))
  }

  /**
   * The one way an utterance leaves this page — typed, or heard. Returns the
   * request so a flush of more than one turn can send them **in order**: a
   * recording that had to be split is still one thing the person said, and
   * two overlapping writes could land the halves the wrong way round. Every
   * post runs through one queue (`enqueuePost`, mesa task 1353): a post awaits
   * the ink's flatten before its request, so two posts fired together could
   * otherwise both carry the same ink, or a post with none overtake one still
   * flattening. `carriesMedia` gates both the whiteboard's ink and a staged
   * pasted image (mesa task 1475) alike — a piece of a longer recording other
   * than its carrier turn carries neither.
   */
  function post(text: string, carriesMedia = true) {
    return enqueuePost(() => postNow(text, carriesMedia))
  }

  /**
   * One queued post. A staged pasted image (mesa task 1475) or new ink on the
   * whiteboard (mesa task 1353) rides on this turn — `mediaForTurn` decides
   * between them when both are pending at once, since the server takes at
   * most one picture per turn. The image needs no flatten, so it is sent
   * directly and cleared on success (kept on failure, like a retried draft).
   * Ink is flattened now — at the frozen size, since the layout stays frozen
   * until the send succeeds — read here, inside the queue, so it is exactly
   * what no earlier post has carried. A turn that is a piece of a longer
   * recording leaves both to the last piece. A flatten that fails sends the
   * words alone, says so, and leaves the ink new for the next turn. Never
   * rejects: a failed send is reported and its words put back.
   */
  function postNow(text: string, carriesMedia: boolean): Promise<void> {
    const pendingInkNow = carriesMedia ? pendingInk(inkRef.current) : null
    const stagedImage = carriesMedia ? pastedImageRef.current : null
    const media = mediaForTurn(stagedImage !== null, pendingInkNow !== null)

    if (media === 'image') {
      return sendLiveUtterance(
        text,
        undefined,
        viewNow.current(),
        { png_base64: stagedImage!.png_base64 },
        utteranceClient(client, hostOwnsMicRef.current),
      ).then(
        () => {
          armThinking(carriesMedia)
          setPastedImage(null)
          refetch()
        },
        (err: unknown) => {
          setActionError(err instanceof Error ? err.message : String(err))
          setOpen(true)
          if (draftRef.current === '') updateDraft(text)
          // The staged image is kept on failure, exactly as a retried draft.
        },
      )
    }

    const pending = media === 'ink' ? pendingInkNow : null
    const flatten = flattenInk.current
    const drawn: Promise<string | null> =
      pending !== null && pending.frame !== null && flatten !== null
        ? flatten(pending.boardId, pending.strokes, pending.images, pending.frame).catch(() => null)
        : Promise.resolve(null)
    return drawn
      .then((png) => {
        const carried = pending !== null && png !== null ? { ...pending, png } : null
        return sendLiveUtterance(
          text,
          carried === null ? undefined : { board_id: carried.boardId, png_base64: carried.png },
          viewNow.current(),
          undefined,
          utteranceClient(client, hostOwnsMicRef.current),
        ).then(() => ({ carried, dropped: pending !== null && png === null }))
      })
      .then(
        ({ carried, dropped }) => {
          armThinking(carriesMedia)
          if (carried !== null) {
            updateInk((book) => markInkSent(book, carried.boardId, carried.strokes, carried.images))
          }
          if (dropped) {
            setActionError(
              'your drawing could not be attached — it stays on the board for your next turn',
            )
            setOpen(true)
          }
          refetch()
        },
        (err: unknown) => {
          setActionError(err instanceof Error ? err.message : String(err))
          // The failure is only visible inside the panel, so a closed one opens.
          setOpen(true)
          // The line was never recorded, so it belongs back in the box rather
          // than lost — re-dictating it is the one thing a person cannot redo.
          // It goes back in unmarked: Enter is simply how it is retried. The
          // ink it carried is not marked sent, so it is still new.
          if (draftRef.current === '') updateDraft(text)
        },
      )
  }

  useEffect(() => {
    postRef.current = post
  })

  // Whether the person is being heard right now — the recording so far, a
  // segment still on its way back from `auris`, or a frame audible recently
  // enough to still count (mesa task 1073). One predicate, `showsHearing`,
  // for both this and the status pill above the composer, because they are
  // the same question asked twice.
  //
  // The hold is what this used to be missing. `level >= onsetRms` is a single
  // audio frame, so it chattered between syllables, and the two signals it
  // was or-ed with are edge-triggered and do not overlap — so the sign of
  // being heard blinked its way through every sentence. `voicedAt` held for
  // `HEARING_HOLD_MS` bridges the VAD's own hangover into the in-flight
  // segment, and the effect beside its state is what renders the moment it
  // runs out. Still auris-path-only, exactly as before: `voicedAt` and
  // `level` are written only inside the capture effect and `hearing` only by
  // the chain that effect enqueues on, so on the browser path (mesa task 957)
  // this falls through to that path's real `interim` guess instead.
  const voiced = showsHearing({
    recording: '',
    interim: '',
    hearing,
    voicedAt,
    // eslint-disable-next-line react-hooks/purity -- the hold is judged against the render's own clock; the `voicedAt` effect re-renders when it runs out
    now: Date.now(),
    holdMs: HEARING_HOLD_MS,
  })

  // What the header band says about the conversation (`liveIndicator.ts`):
  // mesa speaking, the person being heard, the agent at work, or the
  // microphone simply open.
  const indicator = headerIndicator({
    live,
    joined: unlocked,
    speaking,
    recognizes,
    // The recording counts as being heard (task 889): between two settled
    // sentences the guess is empty for a beat, and bars that drop back to
    // "listening" there would say mesa had taken what was said and moved on
    // — when in fact it is still held, waiting for the switch. `voiced` folds
    // in the same idea one level lower: `liveIndicator.ts` only ever checks
    // whether this string is empty, never what it says, so `'hearing'` is a
    // placeholder in exactly the sense `recording`/`interim` themselves were.
    interim: voiced ? 'hearing' : interim !== '' ? interim : recording,
    draft,
    paused,
    // The agent's own half of the band (mesa task 894), and the only part of
    // it the server knows: `working_since` is stamped when the agent takes an
    // utterance and cleared when it goes back to waiting, so it arrives on the
    // 2s poll the page already makes and needs no state of its own here.
    working: session?.working_since != null,
    // Resting at a handoff while the dream pass runs (mesa task 1155): the
    // same poll, the same shape, and it outranks the span the outgoing
    // agent may have left on the row.
    resting: session?.resting_since != null,
  })

  // The agent watcher's centre orb wears what the floating orb does (naru
  // task 2632, `liveMarkFeed.ts`); null when this browser is not in it, so the
  // watcher falls back to the server's poll.
  const feedOn = (live && unlocked) || glowing
  const feedState = live && unlocked ? indicator : null
  const feedOffer = glowing && offer !== null
  useEffect(() => {
    setLiveMarkFeed(feedOn ? { state: feedState, level, speechRms, offer: feedOffer } : null)
  }, [feedOn, feedState, level, feedOffer])
  useEffect(() => () => setLiveMarkFeed(null), [])

  // The thinking cue (mesa task 1620): `nextThinking` decides when it is
  // over (speech, pause, end, leaving, or work finished with nothing to say),
  // with a cap for a session nothing answers. Armed, it only keeps the chime
  // to once per utterance; the pulse that followed it is gone (naru task 2611).
  const working = session?.working_since != null
  const thinkingNext = nextThinking(thinking, {
    live,
    joined: unlocked,
    paused,
    speaking,
    working,
    turns,
    ownsVoice: (turn) =>
      spokenTurnVerdict(turn, session?.speaker ?? null, client, speechMuted) === 'speak',
  })
  // Derived during render (the documented adjust-state pattern): `nextThinking`
  // returns `thinking` itself when nothing changes, so this settles at once.
  if (thinkingNext !== thinking) setThinking(thinkingNext)
  useEffect(() => {
    if (!thinking.armed) return undefined
    const cap = window.setTimeout(() => setThinking(IDLE), MAX_ARMED_MS)
    return () => window.clearTimeout(cap)
  }, [thinking.armed])

  const groups = turnGroups(turns)
  const replayState = (turn: LiveTurn) =>
    replayControl(turn, {
      unlocked,
      speechMuted,
      paused,
      liveSounding,
      replaying: replayingId,
    })
  // One round replay button (mesa task 1449's handler, task 1565's look).
  const renderReplay = (turn: LiveTurn, cls: string) => {
    const replay = replayState(turn)
    if (replay === 'hidden') return null
    const label = replay === 'stop' ? 'stop replaying' : 'replay this message'
    return (
      <button
        type="button"
        className={`live-turn-replay ${cls}`}
        aria-label={label}
        title={label}
        tabIndex={open ? undefined : -1}
        disabled={replay === 'disabled'}
        onClick={() => toggleReplay(turn.id)}
      >
        {replay === 'stop' ? (
          speaking ? (
            <ReplayStopIcon />
          ) : (
            <ReplayPendingIcon />
          )
        ) : (
          <ReplayPlayIcon />
        )}
      </button>
    )
  }
  // A turn's text as the page shows it: the words the voice has reached while
  // it is being spoken, otherwise all of it (mesa task 1555).
  const captioned = (turn: LiveTurn): string => {
    const heard = turn.played_at !== null
    if (
      captionHeld({
        captionId,
        turnId: turn.id,
        heard,
        captioned: captionedIds.has(turn.id),
        willSpeak:
          live && spokenTurnVerdict(turn, session?.speaker ?? null, client, speechMuted) === 'speak',
        unlocked,
        paused,
      })
    ) {
      return ''
    }
    return captionActive({
      captionId,
      turnId: turn.id,
      heard,
      replaying: replayingId === turn.id,
      speechMuted,
      paused,
    })
      ? turn.text.slice(0, captionChars)
      : turn.text
  }
  // Whether a *live* turn — not a replay — is audibly sounding right now
  // (mesa task 1449): every replay button but the one already sounding reads
  // this to disable itself, so a replay can queue behind live speech but
  // never interrupt it. Derived from `speaking` state rather than the
  // `sounding` ref: refs may not be read during render (nor may a value
  // derived from one flow into rendered output), and `speaking` is state set
  // from the same media events, so a render that sees it true sees a
  // `sounding` ref that already agrees.
  const liveSounding = speaking && replayingId === null
  // Pulled out of the object so its narrowing survives into the handler below.
  const secondary = controls.secondary
  const pauseButton = controls.pause
  // The ambient/live switch (naru task 1746): only with a host (the native
  // shell or the audio server, naru task 2374), in a live session this
  // browser joined. Ambient pauses the run here and asks the host; Live only
  // asks — the host's reply changes the page.
  const ambientCtl = ambientControl(hostPresent, live, unlocked, ambient)
  function askHostAmbient(on: boolean) {
    if (native !== null) {
      native.post({ type: 'ambient', on })
      return
    }
    // A plain browser asks naru serve, and the audio server obeys on its next
    // check-in. A host already in that state answers at once, so a Live press
    // with the listener already off (or a refused Ambient) lands here.
    setActionError(null)
    requestLiveAmbient(on).then(
      (s) => {
        if (s.ambient !== true && !on) applyAmbient(false)
        refetch()
      },
      (err: unknown) => {
        if (on) applyAmbient(false)
        setActionError(err instanceof Error ? err.message : String(err))
        setOpen(true)
      },
    )
  }
  function pressAmbient() {
    if (!ambientCtl) return
    if (ambientCtl.next) {
      setAmbientNow(true)
      pauseNow()
    }
    askHostAmbient(ambientCtl.next)
  }
  // The press that ends the conversation, wherever `liveControls` put it
  // (mesa task 1069): the primary while this browser has joined, the secondary
  // while it has not and `Listen` leads instead. At most one of the two is
  // ever a real End, and the panel head is where it now lives.
  const endButton = endsInHead(controls.primary)
    ? controls.primary
    : endsInHead(secondary)
      ? secondary
      : null
  const statusLine = liveStatusLine(session, speaking, actionError, paused, path === 'unavailable', unlocked, agentEnded)
  // Whether mesa is saying something *right now*, for the status pill above
  // the composer. `sounding` is a ref because the run advances from a media
  // event, ahead of any render — but `speaking` is state, set from the
  // element's own `playing` and cleared everywhere the ref is, so a render
  // that sees `speaking` sees a ref that has already been written.
  const speakingTurn = speaking
    ? // eslint-disable-next-line react-hooks/refs -- read on purpose: `speaking` state guarantees the ref is already written (see above)
      (turns.find((turn) => turn.id === sounding.current) ?? null)
    : null
  const speakingText = speakingTurn === null ? null : spokenText(speakingTurn)
  // The one line above the composer (mesa task 1153, replacing task 1069's
  // preview panel — which showed the words in flight, but at a fixed height
  // that hid the end of them). `showsHearing` is the same visibility rule the
  // panel had, hold included (mesa task 1073): none of the three raw signals
  // covers the person's *first* sentence, which is heard for at least the
  // VAD's hangover before a segment exists to be in flight, so a pill on the
  // raw signals would appear only once a segment was posted and vanish again
  // at every boundary. The hold off the last audible frame is what makes it
  // steady, and it still drops when they go quiet: the timer beside
  // `voicedAt`'s state clears the stamp exactly when the hold runs out, and
  // the capture effect's cleanup clears it the moment the microphone closes.
  const pill = statusPill({
    speaking: speakingText !== null,
    // The report about the agent (mesa task 1157): its job blocked on a
    // prompt, straight off the poll.
    blocked: (data?.blocked ?? null) !== null,
    heard: showsHearing({
      recording,
      interim,
      hearing,
      voicedAt,
      // eslint-disable-next-line react-hooks/purity -- as for `voiced` above: the render's own clock, re-rendered by the `voicedAt` effect
      now: Date.now(),
      holdMs: HEARING_HOLD_MS,
    }),
    // One-shot transcription has no partial result to show mid-segment
    // (mesa task 957), so the note while a segment is on its way back from
    // `auris` is the sign anything is happening; the browser path's own
    // interim guess is the same sign, and reads as plain hearing.
    transcribing: interim === '' && hearing > 0,
  })

  // The three pieces of the conversation panel, rendered by whichever surface
  // is showing them (functions, not consts: the compiler declines the whole
  // component over JSX held in a const): the phone tier's one aside, or — docked
  // (mesa task 1567) — the chat and board panels' own portals below.
  // The orb panel (mesa task 1574): the floating orb's sphere, pie, glow and
  // badge (`LiveOrb.tsx`), in the dock — the three presses are the pie's, wired
  // to the very handlers the head's buttons call — and the header controls
  // (`OrbHeaderControls`, mesa task 1579). Everything it shows is this
  // component's own state, so closing a panel never stops the listening.
  const orbProps = {
    state: live && unlocked ? indicator : null,
    level,
    speechRms,
    micAvailable: supported && !blocked,
    micMuted: !micOn,
    speechMuted,
    paused,
    pauseLabel: pauseButton?.label ?? '',
    pauseDisabled: pauseButton?.disabled ?? true,
    canPause: pauseButton !== undefined && pauseButton !== null,
    ambient: ambientCtl ? { label: ambientCtl.label, onPress: pressAmbient } : null,
    onToggleMic: () => toggleListening(!muted && !elsewhere),
    onTogglePause: () => {
      if (pauseButton) togglePause(pauseButton)
    },
    onToggleSpeech: toggleSpeechMuted,
    meta: session !== null ? headMeta(driverModel, data?.context_tokens) : '',
    voiceGuard: session !== null && !!voiceGuard.data?.live,
    end: endButton
      ? {
          label: endButton.label,
          detach: endButton.action === 'detach',
          disabled: endButton.disabled,
          onPress: () => act(endButton),
        }
      : null,
    // The ambient "can help" offer (naru task 1700): glows the idle orb, and
    // a press on it is a start that carries the overheard text.
    offer: glowing && offer
      ? {
          title: offerTitle(offer),
          onAccept: () => {
            if (!ambient) {
              act({ label: 'Go live', action: 'start', disabled: pending !== null }, true)
              return
            }
            if (pending !== null || acceptingOffer.current) return
            acceptingOffer.current = true
            // Ambient: the session is already open, so the overheard line
            // becomes a user turn and the host is asked back to live.
            setActionError(null)
            sendLiveUtterance(offer.text, undefined, viewNow.current()).then(
              () => {
                armThinking(false)
                refetch()
                askHostAmbient(false)
              },
              (err: unknown) => {
                setActionError(err instanceof Error ? err.message : String(err))
                setOpen(true)
              },
            ).finally(() => {
              acceptingOffer.current = false
            })
          },
        }
      : null,
  }

  // The head (mesa task 1069): the Naru mark (no word; its accessible
  // name says what is happening), how loud the room has been, and the two
  // presses that belong to a running conversation. It is the
  // panel's own instrument cluster — everything here used to be
  // either in the page header, where it had to answer for a
  // conversation whose panel was usually shut, or nowhere.
  const renderHead = () => (
    <div className="live-sidebar-head">
      {/* The one thin toolbar (mesa task 1483, replacing the
          per-pane fold arrows and pane headers): the four layout
          toggles on the left, the session's own state and presses
          on the right. Frozen ink locks the four, as it locked the
          fold buttons and the arrangement toggle they replace —
          each one moves or resizes the board the strokes are
          pinned to. With no board history there is one pane and
          nothing to lay out, so none of them is offered.

          Docked, there is no toolbar at all (naru task 2310): the
          dock tab is the panel's head, and the mark, the context
          readout and every press live in the page header
          (`OrbHeaderControls`). */}
      {!dock && <div className="live-head-row live-toolbar">
        {hasBoards && !dock && (
          <div className="live-toolbar-panes">
            <button
              type="button"
              className="live-icon"
              aria-label={boardExpanded ? 'hide the whiteboard' : 'show the whiteboard'}
              title={boardExpanded ? 'Hide the board' : 'Show the board'}
              aria-pressed={boardExpanded}
              tabIndex={open ? undefined : -1}
              disabled={frozen}
              onClick={() => togglePaneShown('board')}
            >
              <BoardMark />
            </button>
            <button
              type="button"
              className="live-icon"
              aria-label={
                chatExpanded ? 'hide the conversation' : 'show the conversation'
              }
              title={chatExpanded ? 'Hide the chat' : 'Show the chat'}
              aria-pressed={chatExpanded}
              tabIndex={open ? undefined : -1}
              disabled={frozen}
              onClick={() => togglePaneShown('chat')}
            >
              <ChatMark />
            </button>
            <button
              type="button"
              className="live-icon live-panel-swap"
              aria-label="swap the whiteboard and the conversation"
              title="Swap board and chat"
              aria-pressed={layout.swapped}
              tabIndex={open ? undefined : -1}
              disabled={frozen}
              onClick={toggleSwapped}
            >
              <SwapMark />
            </button>
            {/* Stacked vs. side by side (mesa task 1447). The phone
                drawer forces a column, so the toggle would do
                nothing there. */}
            {!phone && (
              <button
                type="button"
                className="live-icon live-panel-arrange"
                aria-label={
                  layout.arrangement === 'stacked'
                    ? 'put the whiteboard beside the conversation'
                    : 'put the whiteboard above the conversation'
                }
                title={
                  layout.arrangement === 'stacked' ? 'Side by side' : 'Stacked'
                }
                tabIndex={open ? undefined : -1}
                disabled={frozen}
                onClick={() =>
                  setArrangement(layout.arrangement === 'stacked' ? 'side' : 'stacked')
                }
              >
                <ArrangeMark side={layout.arrangement === 'side'} />
              </button>
            )}
          </div>
        )}
        {/* The Naru waveform mark (mesa task 1544): the one picture of
            the conversation, no text — its colour and motion are the
            state, and its accessible name says it. */}
        <div className="live-head-aperture">
          <NaruMark
            state={indicator}
            level={level}
            speechRms={speechRms}
            micReady={recognizes}
          />
        </div>
        {session !== null && voiceGuard.data?.live && (
          <span className="live-head-guard" title={GUARD_CHIP_TITLE}>
            voice guard
          </span>
        )}
        {session !== null && headMeta(driverModel, data?.context_tokens) !== '' && (
          <span className="live-head-ctx">
            {headMeta(driverModel, data?.context_tokens)}
          </span>
        )}
        {session !== null && (
          <span className="live-head-clock">
            <LiveElapsed startedAt={session.started_at} />
          </span>
        )}
        <div className="live-head-actions">
          {/* Offered on the same terms as Pause: there is a live
            conversation, this browser is in it, and the microphone
            could actually open — a browser with no recognizer, or one
            whose microphone was refused, has nothing for this switch
            to do, and the caption below says which of the two it is.
            A switch reading "listening" before the conversation has
            started would claim something that is not happening.

            A press, not a hold (mesa task 1069 kept this deliberately):
            it is the same toggle the ⌘/Ctrl+Shift+L chord drives, and
            the two must not mean different things. */}
          {live && unlocked && supported && !blocked && (
            <button
              type="button"
              className={`live-icon live-mic${micOn ? ' live-on' : ''}`}
              aria-pressed={micOn}
              disabled={micWaiting}
              aria-label={micOn ? 'stop listening' : micOffLabel.toLowerCase()}
              // Out of the tab order while the panel is clipped, for
              // the same reason the close button is: `pointer-events`
              // stops the mouse, not a Tab, and an invisible control
              // that toggles the microphone on Enter is worse than a
              // button nobody can reach.
              tabIndex={open ? undefined : -1}
              title={`${micOn ? 'Stop listening' : micOffLabel} (${listenChordLabel})`}
              onClick={() => toggleListening(!muted && !elsewhere)}
            >
              <MicMark />
            </button>
          )}
          {/* Muting Naru's voice (mesa task 1327), on Pause's terms:
              live, and this browser is in it. The microphone and
              the transcript carry on; only the speech stops. */}
          {pauseButton && (
            <button
              type="button"
              className="live-icon live-icon-speech"
              aria-pressed={speechMuted}
              aria-label={
                speechMuted ? 'unmute spoken replies' : 'mute spoken replies'
              }
              title={speechMuted ? 'Unmute spoken replies' : 'Mute spoken replies'}
              tabIndex={open ? undefined : -1}
              onClick={toggleSpeechMuted}
            >
              <SpeakerMark muted={speechMuted} />
            </button>
          )}
          {/* Stepping out without ending it (mesa task 882) — offered
              only while the conversation is live and this browser is
              in it. Sits before End so the press that destroys the
              conversation stays last. */}
          {ambientCtl && (
            <button
              type="button"
              className="live-icon live-icon-ambient"
              aria-label={
                ambientCtl.label === 'Ambient' ? 'switch to ambient mode' : 'switch to live mode'
              }
              title={ambientCtl.label}
              tabIndex={open ? undefined : -1}
              onClick={() => pressAmbient()}
            >
              {ambientCtl.icon === 'ambient' ? <AmbientMark /> : <LiveWaveMark />}
            </button>
          )}
          {pauseButton && !ambient && (
            <button
              type="button"
              className="live-icon live-icon-pause"
              aria-label={
                paused ? 'resume the conversation' : 'pause the conversation'
              }
              title={pauseButton.label}
              // Out of the tab order while the panel is clipped, for
              // the reason the close button is: `pointer-events`
              // stops the mouse, not a Tab.
              tabIndex={open ? undefined : -1}
              disabled={pauseButton.disabled}
              onClick={() => togglePause(pauseButton)}
            >
              {paused ? <ResumeMark /> : <PauseMark />}
            </button>
          )}
          {endButton && (
            <button
              type="button"
              className="live-icon live-icon-end"
              aria-label={endButton.action === 'detach' ? 'detach from the conversation' : 'end the conversation'}
              title={endButton.label}
              tabIndex={open ? undefined : -1}
              disabled={endButton.disabled}
              onClick={() => act(endButton)}
            >
              {endButton.action === 'detach' ? <DetachMark /> : <EndMark />}
            </button>
          )}
          <button
            type="button"
            className="live-icon live-sidebar-close"
            aria-label="hide the conversation"
            // Out of the tab order while clipped: an invisible button a Tab
            // can land on is a trap. The textarea stays tabbable — it is the
            // one element meant to hold focus while the panel is shut.
            tabIndex={open ? undefined : -1}
            onClick={() => {
              setOpen(false)
            }}
          >
            <CloseMark />
          </button>
        </div>
      </div>}

      {/* One sentence under the toolbar, only when there is something
          to say (an error, paused, resting, ended, no agent, speech
          unavailable): the plain listening state is silent, so the
          head stays a single row. */}
      {statusLine !== null && (
        <div className={`live-head-status ${actionError !== null ? 'error' : 'muted'}`}>
          {statusLine}
        </div>
      )}

      {/* naru-audio is older than this Naru needs (naru task 2282): a
          warning only, audio keeps working. */}
      {audio?.version_warning && (
        <div className="live-version-warning" role="status">
          {audio.version_warning}
        </div>
      )}

      {/* The server's speech engine is not ready (mesa task 1390,
          design §4.4): said loudly, with the way to fix it and a
          Retry, rather than quietly falling back to the browser's
          recognizer. */}
      {banner !== null && (
        <div className="live-unavailable" role="alert">
          <span className="live-unavailable-text">{banner.text}</span>
          <div className="live-unavailable-actions">
            {banner.command !== null && (
              <>
                <code className="live-unavailable-command">{banner.command}</code>
                <button
                  type="button"
                  className="live-unavailable-copy"
                  tabIndex={open ? undefined : -1}
                  onClick={() => {
                    void navigator.clipboard
                      ?.writeText(banner.command ?? '')
                      .catch(() => undefined)
                  }}
                >
                  Copy
                </button>
              </>
            )}
            <button
              type="button"
              className="live-unavailable-retry"
              tabIndex={open ? undefined : -1}
              disabled={retrying}
              onClick={retryProbe}
            >
              {retrying ? 'Retrying…' : 'Retry'}
            </button>
          </div>
        </div>
      )}
    </div>
  )
  // The whiteboard's "New board" (mesa task 1580): a blank board in this
  // conversation, polled in at once rather than on the next tick.
  const newBoard = async (): Promise<number | null> => {
    try {
      const board = await createLiveBoard()
      refetch()
      return board.id
    } catch (err) {
      setActionError(err instanceof Error ? err.message : String(err))
      return null
    }
  }
  const renderBoardPanel = () => (
    <LiveBoardPanel
      boards={panelBoards}
      hasMore={boardHistory.hasMore}
      onMore={moreBoards}
      onPin={pinBoard}
      expanded={boardExpanded}
      onHide={hideBoard}
      micCapturing={micCapturing({ live, joined: unlocked, supported, blocked, paused, muted })}
      ink={ink}
      onInk={updateInk}
      flattenRef={flattenInk}
      showingRef={boardShowing}
      onNewBoard={live ? newBoard : undefined}
      onShowBoard={restoreInk}
    />
  )
  const composerShownNow = composerShown({
    hovered: composerHovered,
    focused: composerFocused,
    draft,
    staged: pastedImage !== null,
  })
  const renderChatBody = () => (
    <div
      className="live-chat-body"
      onMouseMove={(e) => {
        const bottom = e.currentTarget.getBoundingClientRect().bottom
        const box = composerRef.current
        composerHover(
          inRevealZone({
            y: e.clientY,
            bottom,
            composerTop: box && composerShownNow ? box.getBoundingClientRect().top : null,
          }),
        )
      }}
      onMouseLeave={() => composerHover(false)}
    >
      <div className="live-transcript" ref={scrollerRef} onScroll={onTranscriptScroll}>
        {groups.length === 0 ? (
          <p className="muted">
            Nothing said yet. Press {controls.primary.label} to begin.
          </p>
        ) : (
          groups.map((group) => (
            <div
              key={group.turns[0].id}
              className={`live-group live-${group.role}`}
            >
              {/* No speaker/clock line above the bubbles (naru task 2310):
                  the bubble's side and colour say who spoke, and each
                  bubble keeps its own hover replay button. A notice is
                  the one exception — it looks like Naru's bubble but is
                  Naru's own system line, so it keeps its label. */}
              {group.notice && (
                <div className="live-meta">
                  <span className="live-who">{turnLabel(group.role, group.notice)}</span>
                </div>
              )}
              {group.turns.map((turn) => {
                return (
                  <div key={turn.id} className="live-turn">
                    {/* Plain text, never markdown: a mesa turn is
                        prose meant to be *spoken*, and a user turn
                        is untrusted dictation. */}
                    {turn.text !== '' && (
                      <div className="live-text">
                        {(isNaruRole(group.role) ? turnSegments : taskSegments)(
                          captioned(turn),
                        ).map((seg, i) =>
                          seg.kind === 'tone' ? (
                            <span key={i} className="live-tone">
                              {seg.text}
                            </span>
                          ) : seg.kind === 'task' ? (
                            <a
                              key={i}
                              className="live-task-chip"
                              href={taskHash(seg.id)}
                              tabIndex={open ? undefined : -1}
                            >
                              {seg.text}
                            </a>
                          ) : (
                            seg.text
                          ),
                        )}
                      </div>
                    )}
                    {/* The person's board ink or a picture they pasted
                        (mesa task 1475) — a small thumbnail of what the
                        agent was shown. */}
                    {turn.image_path !== null && (
                      <img
                        src={liveTurnInkUrl(turn.id)}
                        alt=""
                        className="live-turn-image"
                      />
                    )}
                    {navigateTarget(turn) !== null && (
                      <div className="live-navigated">
                        went to {navigateTarget(turn)}
                      </div>
                    )}
                    {sidebarsIntent(turn) !== null && (
                      <div className="live-navigated">
                        {sidebarsIntent(turn) === 'collapse'
                          ? 'collapsed the sidebars'
                          : 'opened the sidebars'}
                      </div>
                    )}
                    {/* Replay (mesa task 1449): re-hear this one
                        bubble on demand — now a round icon that
                        appears beside the bubble on hover (mesa
                        task 1565), the group head holding the
                        always-visible one. */}
                    {renderReplay(turn, 'live-play-side')}
                  </div>
                )
              })}
            </div>
          ))
        )}
        {awayAt !== null && (
          <div className="live-jump">
            <button type="button" className="live-jump-pill" onClick={jumpToLatest}>
              Jump to latest
              {newSince(turns.length, awayAt) > 0 &&
                ` (${newSince(turns.length, awayAt)} new)`}
            </button>
          </div>
        )}
      </div>

      {/* What is happening right now, in one word or two
          (mesa task 1153) — one pill between the settled
          transcript and the box, since at any moment there is
          at most one thing in flight. `statusPill` ranks
          mesa's own line above the person being heard for
          `liveIndicator.ts`'s reason: while she speaks the
          microphone is shut. The row is always rendered, at a
          fixed height, with the text hidden rather than the
          element gone: the composer must not jump as the
          pill comes and goes, and a live region that is
          *mounted* when its text changes is announced where a
          freshly mounted one often is not. */}
      <div
        className={`live-status-pill${
          pill === 'Naru speaking'
            ? ' live-status-mesa'
            : pill !== null
              ? ' live-status-hearing'
              : ''
        }`}
        aria-live="polite"
      >
        {pill ?? ''}
      </div>

      <div
        ref={composerRef}
        className={`live-composer-slot${composerShownNow ? '' : ' live-composer-hidden'}`}
        onFocus={() => setComposerFocused(true)}
        onBlur={(e) => {
          if (e.currentTarget.contains(e.relatedTarget as Node | null)) return
          setComposerFocused(false)
          // A blur with the mouse already away still waits the hide delay,
          // so the box does not vanish the instant focus leaves it.
          if (!composerInZone.current) {
            setComposerHovered(true)
            composerHover(false)
          }
        }}
      >
        <form
          className="live-composer"
          onSubmit={(e) => {
            e.preventDefault()
            send()
          }}
        >
          {/* A picture pasted into the box, staged for the next turn
              (mesa task 1475) — a small chip with a thumbnail and a
              way to drop it before sending. */}
          {pastedImage && (
            <div className="live-pasted-image">
              <img
                src={pastedImage.previewUrl}
                alt="pasted"
                className="live-pasted-image-thumb"
              />
              <button
                type="button"
                className="live-pasted-image-remove"
                aria-label="remove the pasted image"
                onClick={() => setPastedImage(null)}
              >
                ×
              </button>
            </div>
          )}
          {/* The box alone: the microphone switch moved up beside the
              speech mute in the head's presses (mesa task 1551), so
              dictation is reachable with the chat pane hidden. */}
          <div className="live-input-row">
            <textarea
              ref={inputRef}
              className="live-input"
              rows={2}
              value={draft}
              // Paused is the same answer as not-live for the box: nothing typed
              // here would be heard until Resume, and a field that accepts words
              // nobody will read is worse than one that says it is shut.
              disabled={!live || paused}
              placeholder={
                !live
                  ? 'go live to start the conversation'
                  : ambient
                    ? 'ambient — press Live to talk to Naru'
                    : paused
                    ? 'paused — press Resume to talk to Naru'
                    : !autoSend
                      ? 'draft — say "send it" or press Enter to send'
                    : recognizes
                      ? 'listening — or type here'
                      : 'dictate or type here…'
              }
              aria-label="say something to Naru"
              onChange={(e) => {
                // eslint-disable-next-line react-hooks/refs -- an event handler; the compiler counts it as render only because `renderChatBody()` is called while rendering
                updateDraft(e.target.value)
                // Typing or pasting while listening is the person still
                // adding to the recording (mesa task 1351), so the silence
                // wait restarts rather than sending the speech without it.
                // eslint-disable-next-line react-hooks/refs -- as above
                if (recognizes) markHeard()
              }}
              onPaste={(e) => {
                // An image paste (mesa task 1475) is staged rather than
                // typed — a plain text paste falls through unchanged.
                const files = imageFilesFromClipboard(e.clipboardData, Date.now())
                if (files.length === 0) return
                e.preventDefault()
                void stagePastedImage(files[0])
              }}
              onKeyDown={(e) => {
                if (e.key !== 'Enter' || e.shiftKey) return
                // The Enter that commits an IME candidate is not a send: it
                // arrives as a plain `Enter` keydown with `isComposing` set, and
                // acting on it would ship half-converted text. The same guard,
                // for the same reason, as the agent chat composer's.
                if (e.nativeEvent.isComposing) return
                e.preventDefault()
                send()
              }}
            />
            {/* The microphone chooser, folded into a sliders icon
                (mesa task 1565): the real <select> lies invisibly
                over it, so the semantics, the keyboard and the
                native picker are all unchanged. Offered only
                where there is more than one microphone and the
                browser takes a track (`liveDevices.ts`) — a
                control that cannot change what mesa hears is
                worse than no control. */}
            {choosesInput && (
              <label className="live-mic-source" title="Microphone source">
                <SlidersMark />
                <select
                  className="live-input-choice"
                  aria-label="microphone"
                  tabIndex={open ? undefined : -1}
                  value={chosen}
                  onChange={(event) => {
                    const next = event.target.value
                    writeInputChoice(next)
                    setStoredInput(next)
                    // Choosing is asking again: a device that refused
                    // before may be free now, and the person picking it is
                    // who decides to retry.
                    setRefusedInput(null)
                  }}
                >
                  <option value={DEFAULT_INPUT}>Default mic</option>
                  {inputs.map((input, index) => (
                    <option key={input.deviceId} value={input.deviceId}>
                      {inputLabel(input, index)}
                    </option>
                  ))}
                </select>
              </label>
            )}
            {/* Auto-send or draft mode (naru task 2572), beside the mic it
                governs: off, heard turns collect in the box until sent. */}
            <button
              type="button"
              className={`live-auto-send${autoSend ? ' live-on' : ''}`}
              aria-pressed={autoSend}
              aria-label="auto-send"
              tabIndex={open ? undefined : -1}
              title={
                autoSend
                  ? 'Auto-send on: each pause sends what you said. Click for draft mode.'
                  : 'Draft mode: speech collects in the box until you send it. Click to auto-send.'
              }
              onClick={() => {
                writeAutoSend(!autoSend)
                autoSendRef.current = !autoSend
                setAutoSend(!autoSend)
              }}
            >
              {autoSend ? 'Auto' : 'Draft'}
            </button>
            {live && unlocked && supported && !blocked && (
              <button
                type="button"
                className={`live-composer-mic${micOn ? ' live-on' : ''}`}
                aria-pressed={micOn}
                disabled={micWaiting}
                aria-label={micOn ? 'stop listening' : micOffLabel.toLowerCase()}
                tabIndex={open ? undefined : -1}
                title={`${micOn ? 'Stop listening' : micOffLabel} (${listenChordLabel})`}
                onClick={() => toggleListening(!muted && !elsewhere)}
              >
                <MicMark />
              </button>
            )}
            <button
              type="submit"
              className="live-send"
              aria-label="send"
              title="Send (Enter)"
              tabIndex={open ? undefined : -1}
              disabled={!live || paused}
            >
              <SendMark />
            </button>
          </div>
          {/* The one quiet line under the box (mesa task 1565):
              the chord, or whatever `captureHint` has to say in a
              state that is not the plain resting one, and which
              microphone is in use. */}
          {(() => {
            const hint = quietHint({
              live,
              joined: unlocked,
              path,
              blocked,
              listening: recognizes,
              paused,
              muted,
              chord: listenChordLabel,
              elsewhere,
            })
            const micName =
              chosen === DEFAULT_INPUT
                ? 'default mic'
                : inputLabel(
                    inputs.find((i) => i.deviceId === chosen) ?? inputs[0],
                    Math.max(
                      0,
                      inputs.findIndex((i) => i.deviceId === chosen),
                    ),
                  )
            return (
              <div className="live-caption">
                <span
                  className="live-hint muted"
                  title={hint.chord === null ? hint.text : undefined}
                >
                  {hint.chord !== null && <kbd>{hint.chord}</kbd>} {hint.text}
                </span>
                {choosesInput && (
                  <span className="live-hint-mic muted">{micName}</span>
                )}
              </div>
            )
          })()}
        </form>
      </div>
    </div>
  )

  return (
    <div className="live-hub">
      {/* Mic / pause / sound (mesa task 1579): in the header beside the usage
          chips, on the dock tiers, so they need no orb panel mounted. The
          phone tier's floating orb carries them as its pie. */}
      {dock && live && <OrbHeaderControls {...orbProps} />}
      {controls.panel && !dock && (
        <button
          type="button"
          className={`live-toggle live-panel-toggle${open ? ' live-open' : ''}`}
          aria-label="show the conversation"
          aria-expanded={open}
          onClick={() => {
            setOpen(!open)
          }}
        >
          <LiveMark />
        </button>
      )}
      {/* Bringing the whiteboard back (mesa task 1113, folded into the panel
          by 1447): shown once there is history to show and the board section
          is not currently showing it — hidden, or the whole panel closed.
          Shows the section *and* opens the panel, since a hidden section
          inside a closed panel is still nothing on screen. */}
      {/* The floating orb (mesa task 1553): the mark above every page while a
          conversation is live and this browser is in it — the same terms the
          head's Pause and mute buttons are offered on — wired to the very
          handlers those buttons call. */}
      {((live && unlocked) || glowing) && !dock && (
        <LiveOrb {...orbProps} />
      )}
      {hasBoards && !boardShown && !dock && (
        <button
          type="button"
          className="live-toggle live-panel-toggle"
          aria-label="show the whiteboard"
          onClick={() => {
            showBoard()
            if (!dock) setOpen(true)
          }}
        >
          <BoardMark />
        </button>
      )}
      {/* The header keeps only the presses that *begin* a conversation —
          `Go live`, and the `Listen` that joins one already running (mesa
          task 1069). Ending it moved into the panel head, beside Pause and
          the transcript it is about, so the one press that destroys the
          conversation is no longer a neighbour of the one that opens the
          panel. `Going live…` is the exception `endsInHead` names: it is
          labelled `stop` while the spawn runs, and it stays here, where the
          person pressed and is still looking. */}
      {!endsInHead(controls.primary) && (
        <button
          type="button"
          className={`live-toggle${controls.primary.action === 'stop' ? ' live-on' : ''}`}
          disabled={controls.primary.disabled}
          onClick={() => act(controls.primary)}
        >
          {controls.primary.label}
        </button>
      )}
      {/* Present only while there are two things worth doing at once — the
          conversation is running and this browser has not joined it yet. In
          that pair the secondary is the End, which the head takes. */}
      {secondary && !endsInHead(secondary) && (
        <button
          type="button"
          className="live-toggle live-on"
          disabled={secondary.disabled}
          onClick={() => act(secondary)}
        >
          {secondary.label}
        </button>
      )}

      {/* The conversation itself, portalled into the shell's flex row as a
          right-hand sidebar (mesa task 887) — a sibling of the agents one, so
          both can be open at once, either alone, or neither; the popup this
          replaces covered the page it was talking about. The *component*
          stays in the header, because everything that makes it work is
          anchored there (see the module note), so only the rendered panel
          moves — into the slot App keeps in the shell's flex row, which is
          the one place a sidebar can take width from `main` instead of
          floating over it. The slot arrives as a prop rather than being
          looked up here: App renders it in the same commit as this component,
          so there is nothing to find until afterwards.

          It is always mounted and never `display: none`, closed or open, for
          the reason it always was: the capture box inside keeps its focus,
          and the dictation flowing into it, across a close. No `aria-hidden`
          while closed either — the box deliberately keeps real focus, which
          aria-hidden forbids. Closing is CSS width: no route, no stop. */}
      {/* Docked (mesa task 1567): the chat and the whiteboard are two panels,
          each portalled into its own stable host (`lib/dockHosts.ts`) so the
          dock can move either without remounting this component's state. */}
      {dock &&
        createPortal(
          <div className="live-sidebar-body dock-chat" aria-label="the live conversation">
            {renderHead()}
            {error && <p className="error">{error}</p>}
            <div className="live-panel-section live-panel-chat">{renderChatBody()}</div>
          </div>,
          dockHosts.hostFor('chat'),
        )}
      {dock?.orbPanelShown && createPortal(<OrbPanel {...orbProps} />, dockHosts.hostFor('nav-orb'))}
      {dock &&
        createPortal(
          hasBoards || live ? (
            <div className="live-panel-section live-panel-board live-board-section dock-board">
              {renderBoardPanel()}
            </div>
          ) : (
            <p className="muted dock-empty-note">No whiteboard yet — it appears when Naru pushes one.</p>
          ),
          dockHosts.hostFor('board'),
        )}
      {!dock &&
        slot !== null &&
        createPortal(
          <aside
            ref={asideRef}
            className={`live-sidebar${open ? '' : ' collapsed'}${
              resizing ? ' resizing' : ''
            }${boardExpanded ? ' board-open' : ''}`}
            // Nothing stored and nothing dragged means no inline property at
            // all — the `.board-open` class's own default, or the plain
            // panel's, decides (mesa task 1447; both replace the single
            // `min(26rem, 40vw)` this used to be unconditionally). The phone
            // tier's drawer sets `width` directly, so this property does not
            // reach it.
            style={
              (boardExpanded ? panelWidth : chatWidth) === null
                ? undefined
                : ({
                    '--live-sidebar-width': `${
                      (boardExpanded ? panelWidth : chatWidth) ?? 0
                    }px`,
                  } as CSSProperties)
            }
            aria-label="the live conversation"
          >
            {/* Only while open: the pointer cannot reach a clipped edge, and
                a handle on a zero-width aside would straddle the page's own
                right margin. Hidden on the phone tier by App.css. One handle
                for both stored widths (mesa task 1447) — see the drag effect
                above for which one it edits. */}
            {open && (
              <div
                className="live-sidebar-resize-handle"
                onMouseDown={(e) => {
                  e.preventDefault()
                  setResizing(true)
                }}
                onDoubleClick={() => {
                  if (boardExpanded) {
                    panelWidthRef.current = null
                    clearLiveBoardWidth()
                    setPanelWidth(null)
                  } else {
                    chatWidthRef.current = null
                    clearLiveSidebarWidth()
                    setChatWidth(null)
                  }
                }}
              />
            )}
            <div className="live-sidebar-body">
              {renderHead()}

              {error && <p className="error">{error}</p>}

              {/* The two sections (mesa task 1447, replacing the whiteboard's
                  own floating overlay): the board — absent entirely with no
                  history to show — the divider between them while both are
                  showing, and the chat. `LiveBoardPanel` is rendered
                  unconditionally whenever there is a board history, never
                  gated on `boardExpanded`: hiding it is CSS, not unmounting —
                  the reason lives with the component. Swapped is CSS `order`
                  (App.css), so the board never remounts to change places. */}
              <div
                ref={sectionsRef}
                className={`live-panel-sections live-panel-${layout.arrangement}${
                  layout.swapped ? ' live-panel-swapped' : ''
                }`}
              >
                {hasBoards && (
                  <div
                    ref={boardSectionRef}
                    className={`live-panel-section live-panel-board live-board-section${
                      boardExpanded ? '' : ' pane-hidden'
                    }`}
                    // The ratio sets the section's *share*; the frozen
                    // min-size is a floor under it, not an alternative to it
                    // — a flex item never shrinks below its own min-width/
                    // min-height, so this is what stops the outer panel's own
                    // resize handle (never disabled by the freeze) from
                    // shrinking the ratio's share out from under the strokes.
                    style={{
                      ...(boardExpanded && chatExpanded
                        ? { flexBasis: `${layout.ratio * 100}%` }
                        : {}),
                      ...(frozen && frozenSize !== null
                        ? effectiveArrangement === 'side'
                          ? { minWidth: `${frozenSize.width}px` }
                          : { minHeight: `${frozenSize.height}px` }
                        : {}),
                    }}
                  >
                    {renderBoardPanel()}
                  </div>
                )}

                {hasBoards && boardExpanded && chatExpanded && (
                  <div
                    className="live-panel-divider"
                    onMouseDown={(e) => {
                      if (frozen) return
                      e.preventDefault()
                      setRatioResizing(true)
                    }}
                    onDoubleClick={() => {
                      if (frozen) return
                      ratioRef.current = DEFAULT_LIVE_LAYOUT_RATIO
                      setLayout((l) => ({
                        ...l,
                        ratio: DEFAULT_LIVE_LAYOUT_RATIO,
                      }))
                      saveLiveLayoutRatio(DEFAULT_LIVE_LAYOUT_RATIO)
                    }}
                  />
                )}

                <div
                  className={`live-panel-section live-panel-chat${
                    chatExpanded ? '' : ' pane-hidden'
                  }`}
                  style={
                    hasBoards && boardExpanded && chatExpanded
                      ? { flexBasis: `${(1 - layout.ratio) * 100}%` }
                      : undefined
                  }
                >
                  {chatExpanded && renderChatBody()}
                </div>
              </div>
            </div>
          </aside>,
          slot,
        )}

      {/* One player for the whole app, mounted for its whole life: a press
          reaches it directly rather than mounting a new element, and its
          source is set imperatively. */}
      <audio
        ref={player}
        onPlaying={() => setSpeaking(true)}
        onEnded={() => {
          if (sounding.current !== null) ended.current(sounding.current)
        }}
        onError={() => {
          const el = player.current
          const ctx = clock.current
          const id = sounding.current
          if (el === null || ctx === null || id === null) return
          // An element whose source was just cleared has failed at nothing.
          if (playFailure(el.src, liveSpeakUrl(id)) === 'ignore') return
          el.removeAttribute('src')
          el.load()
          playDecoded(id, ctx)
        }}
      />
    </div>
  )
}
