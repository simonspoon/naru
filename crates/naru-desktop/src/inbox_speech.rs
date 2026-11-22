//! Reading an inbox item aloud (task 2994): the web Inbox's transport
//! (`frontend/src/pages/InboxView.tsx`) — play, stop, pause, rewind and the
//! New view's "read all" — over the same route, serve's
//! `GET /api/inbox/{id}/speak` (a streamed WAV in the configured voice).
//!
//! One item is one thread ([`spawn`]): it opens the [`Open`] (the request,
//! answered once the synthesiser has audio), makes the [`Deck`] (the output
//! stream, which is not `Send`, so it is made on the thread that holds it) and
//! decodes the body ([`WavDecoder`]) into the shared [`Tape`] as it lands.
//! The deck plays from the tape's playhead, so a pause holds the head and a
//! rewind moves it back over samples the tape keeps (the web's decoded path
//! keeps every sample too). Setting the stop flag ends the thread and drops
//! the deck, which silences it.
//!
//! **Device safety (`devices.rs`):** the output is
//! [`voice_audio::output_device`], so a debug build opens only `BlackHole 2ch`
//! and nothing else. The speech **speed** is not applied, as in
//! `voice_audio.rs`: there is no pitch-preserving stretcher in the app.

use crate::prefs::voice_audio::{self, Event, Next, Open, PREBUFFER_SECS, WavDecoder};
use crate::resample::{Resampler, to_f32};
use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How far one rewind press goes back (`REWIND_STEP_SECONDS`).
pub const REWIND_STEP_SECS: u32 = 10;

/// A body that stops arriving this long is given up on (`STALL_SECONDS`).
const STALL: Duration = Duration::from_secs(30);

/// The decoded item and where playback is in it. Shared by the decoding
/// thread (which appends) and the deck (which plays from `head`).
#[derive(Debug, Default)]
pub struct Tape {
    samples: Vec<f32>,
    head: usize,
    /// The deck's rate, once it is open.
    rate: u32,
    /// The prebuffer is in: the deck may play.
    started: bool,
    paused: bool,
}

impl Tape {
    /// The next `out.len()` mono samples, silence while not started, paused
    /// or caught up with what has arrived.
    pub fn fill(&mut self, out: &mut [f32]) {
        let mut n = 0;
        if self.started && !self.paused {
            n = out.len().min(self.samples.len() - self.head);
            out[..n].copy_from_slice(&self.samples[self.head..self.head + n]);
            self.head += n;
        }
        out[n..].fill(0.0);
    }

    /// Moves the playhead back [`REWIND_STEP_SECS`]; false when it already
    /// sits at the start (`rewindTarget` answering `null`).
    pub fn rewind(&mut self) -> bool {
        match rewind_target(self.head, (REWIND_STEP_SECS * self.rate) as usize) {
            Some(head) => {
                self.head = head;
                true
            }
            None => false,
        }
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    /// Everything that has arrived has been played.
    fn played_out(&self) -> bool {
        self.head >= self.samples.len()
    }
}

/// Where a rewind of `step` samples puts a playhead at `head`, or `None` when
/// it cannot move (`rewindTarget`: the start of the item is the floor).
pub fn rewind_target(head: usize, step: usize) -> Option<usize> {
    let target = head.saturating_sub(step);
    (target < head).then_some(target)
}

/// The items a "read all" run speaks, oldest first (`readAllQueue`): unread
/// and not archived, by id.
pub fn read_all_queue(items: &[naru::core::InboxItem]) -> Vec<i64> {
    let mut ids: Vec<i64> = items
        .iter()
        .filter(|i| i.read_at.is_none() && i.archived_at.is_none())
        .map(|i| i.id)
        .collect();
    ids.sort_unstable();
    ids
}

/// The item after `current` in `queue`, or `None` when the run is over or
/// never held it (`nextInQueue`).
pub fn next_in_queue(queue: &[i64], current: i64) -> Option<i64> {
    let at = queue.iter().position(|&id| id == current)?;
    queue.get(at + 1).copied()
}

/// Something playing a [`Tape`]: the output device, or a test's drain.
pub trait Deck {
    /// The rate it plays the tape at.
    fn rate(&self) -> u32;
}

/// Makes the [`Deck`] for a tape, on the playback thread.
pub type DeckFactory = Arc<dyn Fn(Arc<Mutex<Tape>>) -> Result<Box<dyn Deck>, String> + Send + Sync>;

/// Makes the [`Open`] that asks for item `id`'s audio.
pub type SourceFactory = Arc<dyn Fn(i64) -> Open + Send + Sync>;

struct DeviceDeck {
    _stream: Stream,
    rate: u32,
}

impl Deck for DeviceDeck {
    fn rate(&self) -> u32 {
        self.rate
    }
}

fn deck_stream<T>(
    dev: &cpal::Device,
    config: &cpal::StreamConfig,
    tape: Arc<Mutex<Tape>>,
) -> Result<Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels).max(1);
    let mut mono = Vec::new();
    dev.build_output_stream(
        config,
        move |data: &mut [T], _| {
            mono.resize(data.len() / channels, 0.0);
            tape.lock().unwrap().fill(&mut mono);
            for (frame, &s) in data.chunks_mut(channels).zip(&mono) {
                frame.fill(T::from_sample(s));
            }
        },
        |e| eprintln!("naru-desktop: inbox speech stream: {e}"),
        None,
    )
    .map_err(|e| e.to_string())
}

/// The real [`DeckFactory`]: the output device under the device rule.
pub fn open_deck(tape: Arc<Mutex<Tape>>) -> Result<Box<dyn Deck>, String> {
    let dev = voice_audio::output_device()?;
    let cfg = dev.default_output_config().map_err(|e| e.to_string())?;
    let stream = match cfg.sample_format() {
        SampleFormat::F32 => deck_stream::<f32>(&dev, &cfg.config(), tape),
        SampleFormat::I16 => deck_stream::<i16>(&dev, &cfg.config(), tape),
        SampleFormat::U16 => deck_stream::<u16>(&dev, &cfg.config(), tape),
        f => Err(format!("unsupported output sample format {f:?}")),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(Box::new(DeviceDeck {
        _stream: stream,
        rate: cfg.sample_rate().0,
    }))
}

/// The real [`SourceFactory`]: `GET <serve>/api/inbox/{id}/speak`, read on
/// its own thread. A refusal (the synthesiser down, say) is serve's own
/// message, as the web row shows it.
pub fn serve_source(base: String) -> SourceFactory {
    Arc::new(move |id| {
        let url = format!("{base}/api/inbox/{id}/speak");
        Box::new(move || {
            use std::io::Read as _;
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .timeout_connect(Some(Duration::from_secs(5)))
                // A stopped item's reader thread ends at the latest when the
                // body stalls this long (the player has stopped polling).
                .timeout_recv_response(Some(STALL))
                .timeout_recv_body(Some(STALL))
                .http_status_as_error(false)
                .proxy(None)
                .max_redirects(0)
                .build()
                .into();
            let mut response = agent.get(&url).call().map_err(|e| format!("{url}: {e}"))?;
            let status = response.status().as_u16();
            if !(200..300).contains(&status) {
                let text = response.body_mut().read_to_string().unwrap_or_default();
                return Err(serde_json::from_str::<serde_json::Value>(&text)
                    .ok()
                    .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
                    .unwrap_or_else(|| format!("{url}: HTTP {status}")));
            }
            let mut body = response.into_body().into_reader();
            let (tx, rx) = std::sync::mpsc::channel::<Result<Vec<u8>, String>>();
            // Ends when the body does, or at the first send after the player
            // has dropped the source (a stop).
            std::thread::spawn(move || {
                let mut buf = [0u8; 16 * 1024];
                loop {
                    let sent = match body.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => tx.send(Ok(buf[..n].to_vec())),
                        Err(e) => {
                            let _ = tx.send(Err(e.to_string()));
                            break;
                        }
                    };
                    if sent.is_err() {
                        break;
                    }
                }
            });
            Ok(Box::new(move || {
                use std::sync::mpsc::TryRecvError;
                match rx.try_recv() {
                    Ok(Ok(chunk)) => Next::Chunk(chunk),
                    Ok(Err(e)) => Next::Failed(e),
                    Err(TryRecvError::Empty) => Next::Pending,
                    Err(TryRecvError::Disconnected) => Next::End,
                }
            }) as voice_audio::Source)
        }) as Open
    })
}

/// Plays what `open` makes onto `tape` through `factory`'s deck until it has
/// been heard (a pause waits), the failure of any step, or `stop`. Blocking;
/// [`spawn`] runs it on a thread. Nothing is reported after a stop.
pub fn play(
    factory: &DeckFactory,
    open: Open,
    tape: &Arc<Mutex<Tape>>,
    stop: &AtomicBool,
    emit: &dyn Fn(Event),
    prebuffer_secs: f64,
) {
    let stopped = || stop.load(Ordering::SeqCst);
    let fail = |why: String| {
        if !stopped() {
            emit(Event::Failed(why));
        }
    };
    let mut source = match open() {
        Ok(s) => s,
        Err(e) => return fail(e),
    };
    if stopped() {
        return;
    }
    let deck = match factory(tape.clone()) {
        Ok(d) => d,
        Err(e) => return fail(e),
    };
    let rate = deck.rate();
    tape.lock().unwrap().rate = rate;
    let held_for = (prebuffer_secs * f64::from(rate)) as usize;
    let mut decoder = WavDecoder::default();
    let mut resampler: Option<Resampler> = None;
    let mut decoded: Vec<f32> = Vec::new();
    let mut started = false;
    let mut quiet_since = Instant::now();
    loop {
        if stopped() {
            return;
        }
        let body_over = match source() {
            Next::Pending => {
                if quiet_since.elapsed() > STALL {
                    true
                } else {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
            }
            Next::Chunk(chunk) => {
                quiet_since = Instant::now();
                match decoder.push(&chunk) {
                    Err(e) => return fail(e),
                    Ok(None) => {}
                    Ok(Some((from, mono))) => {
                        let rs = resampler.get_or_insert_with(|| Resampler::new(from, rate));
                        rs.process(&to_f32(&mono), &mut decoded);
                    }
                }
                false
            }
            Next::End => true,
            // A failure after something decoded ends the item early; before,
            // it is the failure.
            Next::Failed(e) => {
                if started || !decoded.is_empty() || !tape.lock().unwrap().samples.is_empty() {
                    true
                } else {
                    return fail(e);
                }
            }
        };
        let mut t = tape.lock().unwrap();
        t.samples.append(&mut decoded);
        if !started && !t.samples.is_empty() && (body_over || t.samples.len() >= held_for) {
            t.started = true;
            started = true;
            drop(t);
            emit(Event::Playing);
        }
        if body_over {
            break;
        }
    }
    if !started {
        return fail("the audio held no samples".to_string());
    }
    loop {
        while !tape.lock().unwrap().played_out() {
            if stopped() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // The last buffer is still in the device's hands; a rewind pressed
        // meanwhile plays on.
        std::thread::sleep(Duration::from_millis(150));
        if tape.lock().unwrap().played_out() {
            break;
        }
    }
    drop(deck);
    if !stopped() {
        emit(Event::Ended);
    }
}

/// [`play`] on its own thread, with the real prebuffer.
pub fn spawn(
    factory: DeckFactory,
    open: Open,
    tape: Arc<Mutex<Tape>>,
    stop: Arc<AtomicBool>,
    emit: impl Fn(Event) + Send + 'static,
) {
    std::thread::spawn(move || play(&factory, open, &tape, &stop, &emit, PREBUFFER_SECS));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tape(samples: usize, rate: u32) -> Tape {
        Tape {
            samples: (0..samples).map(|i| i as f32).collect(),
            rate,
            started: true,
            ..Tape::default()
        }
    }

    #[test]
    fn the_tape_plays_from_the_head_and_holds_while_paused() {
        let mut t = tape(5, 1);
        let mut out = [9.0; 3];
        t.fill(&mut out);
        assert_eq!(out, [0.0, 1.0, 2.0]);
        t.set_paused(true);
        t.fill(&mut out);
        assert_eq!(out, [0.0; 3]);
        t.set_paused(false);
        t.fill(&mut out);
        // Caught up: the rest is silence until more arrives.
        assert_eq!(out, [3.0, 4.0, 0.0]);
        assert!(t.played_out());
    }

    #[test]
    fn nothing_sounds_before_the_prebuffer_is_in() {
        let mut t = tape(5, 1);
        t.started = false;
        let mut out = [9.0; 2];
        t.fill(&mut out);
        assert_eq!(out, [0.0, 0.0]);
        assert_eq!(t.head, 0);
    }

    #[test]
    fn rewind_goes_back_ten_seconds_and_stops_at_the_start() {
        // rewindTarget's vectors: back one step, floored at the start, and no
        // move from the start itself.
        assert_eq!(rewind_target(25, 10), Some(15));
        assert_eq!(rewind_target(4, 10), Some(0));
        assert_eq!(rewind_target(0, 10), None);
        let mut t = tape(100, 2);
        t.head = 30;
        assert!(t.rewind());
        assert_eq!(t.head, 10);
        assert!(t.rewind());
        assert_eq!(t.head, 0);
        assert!(!t.rewind());
    }

    fn item(id: i64, read: bool, archived: bool) -> naru::core::InboxItem {
        naru::core::InboxItem {
            id,
            project_id: None,
            author: None,
            body: format!("item {id}"),
            kind: naru::core::InboxKind::ChangeRequest,
            created_at: "2026-01-01 00:00:00".into(),
            updated_at: "2026-01-01 00:00:00".into(),
            read_at: read.then(|| "2026-01-01 00:00:01".into()),
            archived_at: archived.then(|| "2026-01-01 00:00:02".into()),
            archive_reason: None,
            archive_outcome: None,
            converted_task_id: None,
            task_id: None,
            task_name: None,
            project_name: None,
        }
    }

    #[test]
    fn read_all_takes_the_new_items_oldest_first() {
        // inboxQueue.test.ts: newest-first in, unread and unarchived only,
        // ascending ids out.
        let items = [
            item(9, false, false),
            item(7, true, false),
            item(5, false, true),
            item(3, false, false),
        ];
        assert_eq!(read_all_queue(&items), [3, 9]);
        assert_eq!(read_all_queue(&[]), Vec::<i64>::new());
    }

    #[test]
    fn the_next_item_is_the_one_after_or_none() {
        assert_eq!(next_in_queue(&[1, 2, 3], 1), Some(2));
        assert_eq!(next_in_queue(&[1, 2, 3], 3), None);
        // An item played on its own never restarts a run.
        assert_eq!(next_in_queue(&[1, 2, 3], 7), None);
        assert_eq!(next_in_queue(&[], 1), None);
    }

    /// A deck that plays the tape as fast as the thread can drain it.
    fn drain() -> DeckFactory {
        Arc::new(|tape: Arc<Mutex<Tape>>| {
            let weak = Arc::downgrade(&tape);
            drop(tape);
            std::thread::spawn(move || {
                while let Some(t) = weak.upgrade() {
                    let mut out = [0.0; 256];
                    t.lock().unwrap().fill(&mut out);
                    drop(t);
                    std::thread::sleep(Duration::from_millis(1));
                }
            });
            struct D;
            impl Deck for D {
                fn rate(&self) -> u32 {
                    16_000
                }
            }
            Ok(Box::new(D) as Box<dyn Deck>)
        })
    }

    fn wav(samples: u32) -> Vec<u8> {
        let data = samples * 2;
        let mut h = Vec::new();
        h.extend_from_slice(b"RIFF");
        h.extend_from_slice(&(36 + data).to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes());
        h.extend_from_slice(&16_000u32.to_le_bytes());
        h.extend_from_slice(&32_000u32.to_le_bytes());
        h.extend_from_slice(&2u16.to_le_bytes());
        h.extend_from_slice(&16u16.to_le_bytes());
        h.extend_from_slice(b"data");
        h.extend_from_slice(&data.to_le_bytes());
        h.extend(std::iter::repeat_n(0x10u8, data as usize));
        h
    }

    fn run(open: Open) -> Vec<Event> {
        let events = Mutex::new(Vec::new());
        let tape = Arc::new(Mutex::new(Tape::default()));
        play(
            &drain(),
            open,
            &tape,
            &AtomicBool::new(false),
            &|e| events.lock().unwrap().push(e),
            0.01,
        );
        events.into_inner().unwrap()
    }

    #[test]
    fn an_item_sounds_then_ends() {
        let events = run(Box::new(|| Ok(voice_audio::whole(wav(1600)))));
        assert_eq!(events, [Event::Playing, Event::Ended]);
    }

    #[test]
    fn a_refused_request_is_the_failure() {
        let events = run(Box::new(|| Err("speech synthesis is not installed".into())));
        assert_eq!(
            events,
            [Event::Failed("speech synthesis is not installed".into())]
        );
    }

    #[test]
    fn a_stop_reports_nothing() {
        let events = Mutex::new(Vec::new());
        play(
            &drain(),
            Box::new(|| Ok(voice_audio::whole(wav(1600)))),
            &Arc::new(Mutex::new(Tape::default())),
            &AtomicBool::new(true),
            &|e| events.lock().unwrap().push(e),
            0.01,
        );
        assert!(events.into_inner().unwrap().is_empty());
    }
}
