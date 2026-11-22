//! Playing speech from the Settings screen (task 2963): the voice **test**
//! (naru-audio speaking `speech::SAMPLE` in the drafted voice) and the design
//! panel's takes. The web hands a streamed WAV to an `<audio>` element or a
//! Web Audio clock (`speechStream.ts`, `wavStream.ts`); here the WAV is decoded
//! ([`WavDecoder`], a port of `wavStream.ts`), resampled to the output
//! device's rate and queued on an output-only stream ([`open_output`]).
//!
//! **Device safety (a hard rule, `devices.rs`):** a debug build opens only the
//! output named exactly `BlackHole 2ch` and, when it is absent, opens nothing
//! and fails with an error; a release build takes the system default. The rule
//! is `devices::choose`, not a copy of it.
//!
//! One playback is one thread ([`spawn`]): it asks the [`Source`] for the
//! audio, makes the [`Out`] (a cpal stream is not `Send`, so the device is
//! made on the thread that uses it, as `live.rs` makes its `Io`), holds about
//! [`PREBUFFER_SECS`] of audio before the first sample sounds (the synthesiser
//! writes at roughly real time and its first chunk is a tenth of a second, as
//! `speechStream.ts` explains) and then keeps queueing as chunks land. Setting
//! the stop flag ends it and drops the device, which silences it. The speech
//! **speed** is not applied: there is no pitch-preserving stretcher in the app
//! (the live conversation does not apply it either).

use crate::devices::{Pick, choose};
use crate::resample::{Resampler, to_f32};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Seconds of audio held before the first sample sounds, unless the body ends
/// sooner (`speechPlayback.ts`'s `PREBUFFER_SECONDS`, kept short).
pub const PREBUFFER_SECS: f64 = 1.5;

/// A body that stops arriving this long is given up on (`STALL_SECONDS`).
const STALL: Duration = Duration::from_secs(30);

/// What the playback thread reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// The first samples are queued: it is sounding.
    Playing,
    /// The audio ended and the last sample was played.
    Ended,
    /// It never sounded and now never will, or the device failed.
    Failed(String),
}

// --- WAV ---------------------------------------------------------------------

const HEADER_CAP: usize = 64 * 1024;

/// Where the samples start and what they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WavHeader {
    pub rate: u32,
    pub channels: u16,
    pub data: usize,
}

fn le16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// The header of `bytes` (`parseWavHeader`): `Ok(None)` while it has not all
/// arrived. The chunk list is walked rather than assuming the 44-byte layout;
/// a streamed `data` size is a placeholder, so `data` is never skipped over.
pub fn parse_wav_header(bytes: &[u8]) -> Result<Option<WavHeader>, String> {
    if bytes.len() < 12 {
        return Ok(None);
    }
    if &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("the audio did not arrive as a WAV".to_string());
    }
    let mut format: Option<(u32, u16)> = None;
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = le32(bytes, at + 4) as usize;
        let body = at + 8;
        if id == b"fmt " {
            if body + 16 > bytes.len() {
                return Ok(None);
            }
            if le16(bytes, body) != 1 || le16(bytes, body + 14) != 16 {
                return Err("the audio is not 16-bit PCM".to_string());
            }
            format = Some((le32(bytes, body + 4), le16(bytes, body + 2)));
        } else if id == b"data" {
            let (rate, channels) = format.ok_or("the audio declared no format")?;
            if channels == 0 {
                return Err("the audio has no channels".to_string());
            }
            return Ok(Some(WavHeader {
                rate,
                channels,
                data: body,
            }));
        }
        at = body.saturating_add(size).saturating_add(size % 2);
    }
    if bytes.len() > HEADER_CAP {
        return Err("the audio did not arrive as a WAV".to_string());
    }
    Ok(None)
}

/// A streaming 16-bit PCM WAV decoder (`createWavDecoder`): chunks in, mono
/// samples out. The header may span chunks and a chunk may cut a frame.
#[derive(Default)]
pub struct WavDecoder {
    pending: Vec<u8>,
    format: Option<(u32, u16)>,
}

impl WavDecoder {
    /// The mono samples in `chunk` (several channels averaged) and their rate,
    /// or `None` while the header is still incomplete.
    pub fn push(&mut self, chunk: &[u8]) -> Result<Option<(u32, Vec<i16>)>, String> {
        self.pending.extend_from_slice(chunk);
        if self.format.is_none() {
            let Some(h) = parse_wav_header(&self.pending)? else {
                return Ok(None);
            };
            self.format = Some((h.rate, h.channels));
            self.pending.drain(..h.data);
        }
        let Some((rate, channels)) = self.format else {
            return Ok(None);
        };
        let frame = 2 * usize::from(channels);
        let whole = self.pending.len() - self.pending.len() % frame;
        let mono = self.pending[..whole]
            .chunks_exact(frame)
            .map(|f| {
                let sum: i32 = f
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|s| i32::from(i16::from_le_bytes(*s)))
                    .sum();
                (sum / i32::from(channels)) as i16
            })
            .collect();
        self.pending.drain(..whole);
        Ok(Some((rate, mono)))
    }
}

// --- sources -----------------------------------------------------------------

/// One poll of a [`Source`].
pub enum Next {
    /// Nothing yet.
    Pending,
    Chunk(Vec<u8>),
    End,
    Failed(String),
}

/// The audio, a chunk at a time. Polled, never blocked on, so a stop is heard
/// promptly.
pub type Source = Box<dyn FnMut() -> Next + Send>;

/// Makes the audio (asking the synthesiser may take seconds, so it runs on
/// the playback thread).
pub type Open = Box<dyn FnOnce() -> Result<Source, String> + Send>;

/// A whole WAV already in hand.
pub fn whole(bytes: Vec<u8>) -> Source {
    let mut bytes = Some(bytes);
    Box::new(move || match bytes.take() {
        Some(b) => Next::Chunk(b),
        None => Next::End,
    })
}

/// The chunks of `speech::start`.
pub fn streamed(mut rx: tokio::sync::mpsc::Receiver<Result<Vec<u8>, std::io::Error>>) -> Source {
    use tokio::sync::mpsc::error::TryRecvError;
    Box::new(move || match rx.try_recv() {
        Ok(Ok(chunk)) => Next::Chunk(chunk),
        Ok(Err(e)) => Next::Failed(e.to_string()),
        Err(TryRecvError::Empty) => Next::Pending,
        Err(TryRecvError::Disconnected) => Next::End,
    })
}

// --- output ------------------------------------------------------------------

/// Somewhere samples are played: the output device, or a test's recorder.
pub trait Out {
    /// The rate it plays at.
    fn rate(&self) -> u32;
    /// Queues mono samples at [`Out::rate`].
    fn push(&mut self, samples: &[f32]);
    /// Samples queued and not yet played.
    fn queued(&self) -> usize;
}

/// Makes the [`Out`], on the playback thread.
pub type OutFactory = Arc<dyn Fn() -> Result<Box<dyn Out>, String> + Send + Sync>;

struct Sink {
    _stream: Stream,
    queue: Arc<Mutex<VecDeque<f32>>>,
    rate: u32,
}

impl Out for Sink {
    fn rate(&self) -> u32 {
        self.rate
    }
    fn push(&mut self, samples: &[f32]) {
        self.queue.lock().unwrap().extend(samples);
    }
    fn queued(&self) -> usize {
        self.queue.lock().unwrap().len()
    }
}

fn output_stream<T>(
    dev: &cpal::Device,
    config: &cpal::StreamConfig,
    queue: Arc<Mutex<VecDeque<f32>>>,
) -> Result<Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels).max(1);
    dev.build_output_stream(
        config,
        move |data: &mut [T], _| {
            let mut q = queue.lock().unwrap();
            for frame in data.chunks_mut(channels) {
                frame.fill(T::from_sample(q.pop_front().unwrap_or(0.0)));
            }
        },
        |e| eprintln!("naru-desktop: speech playback stream: {e}"),
        None,
    )
    .map_err(|e| e.to_string())
}

/// The output device under the device rule: `BlackHole 2ch` and nothing else
/// in a debug build, the system default in a release build.
pub fn output_device() -> Result<cpal::Device, String> {
    let host = cpal::default_host();
    let names: Vec<String> = host
        .output_devices()
        .map(|d| d.collect::<Vec<_>>())
        .unwrap_or_default()
        .iter()
        .filter_map(|d| d.name().ok())
        .collect();
    let dev = match choose(cfg!(debug_assertions), "output", &names)? {
        Pick::Default => host
            .default_output_device()
            .ok_or_else(|| "no default audio device".to_string())?,
        Pick::Named(name) => host
            .output_devices()
            .map_err(|e| e.to_string())?
            .find(|d| d.name().ok().as_deref() == Some(name.as_str()))
            .ok_or_else(|| format!("device \"{name}\" went away"))?,
    };
    Ok(dev)
}

/// Opens [`output_device`] as an [`Out`].
pub fn open_output() -> Result<Box<dyn Out>, String> {
    let dev = output_device()?;
    let cfg = dev.default_output_config().map_err(|e| e.to_string())?;
    let queue = Arc::new(Mutex::new(VecDeque::new()));
    let stream = match cfg.sample_format() {
        SampleFormat::F32 => output_stream::<f32>(&dev, &cfg.config(), queue.clone()),
        SampleFormat::I16 => output_stream::<i16>(&dev, &cfg.config(), queue.clone()),
        SampleFormat::U16 => output_stream::<u16>(&dev, &cfg.config(), queue.clone()),
        f => Err(format!("unsupported output sample format {f:?}")),
    }?;
    stream.play().map_err(|e| e.to_string())?;
    Ok(Box::new(Sink {
        _stream: stream,
        queue,
        rate: cfg.sample_rate().0,
    }))
}

// --- playing -----------------------------------------------------------------

/// Plays what `open` makes on `factory`'s output until it has been heard, the
/// failure of any step, or `stop`. Blocking; [`spawn`] runs it on a thread.
/// Nothing is reported after a stop.
pub fn play(
    factory: &OutFactory,
    open: Open,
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
    let mut out = match factory() {
        Ok(o) => o,
        Err(e) => return fail(e),
    };
    let held_for = (prebuffer_secs * f64::from(out.rate())) as usize;
    let mut decoder = WavDecoder::default();
    let mut resampler: Option<Resampler> = None;
    let mut held: Vec<f32> = Vec::new();
    let mut started = false;
    let mut quiet_since = std::time::Instant::now();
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
                quiet_since = std::time::Instant::now();
                match decoder.push(&chunk) {
                    Err(e) => return fail(e),
                    Ok(None) => {}
                    Ok(Some((rate, mono))) => {
                        let rs = resampler.get_or_insert_with(|| Resampler::new(rate, out.rate()));
                        rs.process(&to_f32(&mono), &mut held);
                    }
                }
                false
            }
            Next::End => true,
            // A failure after something decoded ends the item early; before,
            // it is the failure.
            Next::Failed(e) => {
                if started || !held.is_empty() {
                    true
                } else {
                    return fail(e);
                }
            }
        };
        if !held.is_empty() && (started || body_over || held.len() >= held_for) {
            out.push(&held);
            held.clear();
            if !started {
                started = true;
                emit(Event::Playing);
            }
        }
        if body_over {
            break;
        }
    }
    if !started {
        return fail("the audio held no samples".to_string());
    }
    while out.queued() > 0 && !stopped() {
        std::thread::sleep(Duration::from_millis(20));
    }
    // The last buffer is still in the device's hands.
    std::thread::sleep(Duration::from_millis(150));
    if !stopped() {
        emit(Event::Ended);
    }
}

/// [`play`] on its own thread, with the real prebuffer.
pub fn spawn(
    factory: OutFactory,
    open: Open,
    stop: Arc<AtomicBool>,
    emit: impl Fn(Event) + Send + 'static,
) {
    std::thread::spawn(move || play(&factory, open, &stop, &emit, PREBUFFER_SECS));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A canonical 44-byte header, mono 16-bit, with `data` bytes to follow.
    fn header(rate: u32, channels: u16, data: u32) -> Vec<u8> {
        let mut h = Vec::new();
        h.extend(b"RIFF");
        h.extend((36 + data).to_le_bytes());
        h.extend(b"WAVEfmt ");
        h.extend(16u32.to_le_bytes());
        h.extend(1u16.to_le_bytes());
        h.extend(channels.to_le_bytes());
        h.extend(rate.to_le_bytes());
        h.extend((rate * u32::from(channels) * 2).to_le_bytes());
        h.extend((channels * 2).to_le_bytes());
        h.extend(16u16.to_le_bytes());
        h.extend(b"data");
        h.extend(data.to_le_bytes());
        h
    }

    fn pcm(samples: &[i16]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    fn wav(rate: u32, samples: &[i16]) -> Vec<u8> {
        let mut w = header(rate, 1, samples.len() as u32 * 2);
        w.extend(pcm(samples));
        w
    }

    #[test]
    fn the_header_is_found_whatever_chunks_precede_the_data() {
        let w = wav(24_000, &[1, 2]);
        let h = parse_wav_header(&w).unwrap().unwrap();
        assert_eq!((h.rate, h.channels, h.data), (24_000, 1, 44));
        // A LIST chunk (odd length, padded) between fmt and data.
        let mut with_list = w[..36].to_vec();
        with_list.extend(b"LIST");
        with_list.extend(3u32.to_le_bytes());
        with_list.extend([9, 9, 9, 0]);
        with_list.extend(&w[36..]);
        let h = parse_wav_header(&with_list).unwrap().unwrap();
        assert_eq!(h.data, 44 + 12);
        // Not all there yet.
        assert_eq!(parse_wav_header(&w[..20]).unwrap(), None);
        assert_eq!(parse_wav_header(&w[..5]).unwrap(), None);
    }

    #[test]
    fn what_is_not_a_16_bit_pcm_wav_is_refused() {
        assert_eq!(
            parse_wav_header(b"<html>not audio</html>").unwrap_err(),
            "the audio did not arrive as a WAV"
        );
        let mut float = header(24_000, 1, 0);
        float[20] = 3;
        assert_eq!(
            parse_wav_header(&float).unwrap_err(),
            "the audio is not 16-bit PCM"
        );
        let mut eight = header(24_000, 1, 0);
        eight[34] = 8;
        assert!(parse_wav_header(&eight).is_err());
    }

    #[test]
    fn the_decoder_rejoins_a_header_and_a_frame_cut_by_the_chunks() {
        let samples = [100i16, -200, 300, -400, 500];
        let w = wav(24_000, &samples);
        let mut d = WavDecoder::default();
        let mut got = Vec::new();
        // 7-byte chunks cut the header and then the samples mid-frame.
        for c in w.chunks(7) {
            if let Some((rate, mono)) = d.push(c).unwrap() {
                assert_eq!(rate, 24_000);
                got.extend(mono);
            }
        }
        assert_eq!(got, samples);
    }

    #[test]
    fn several_channels_are_averaged_to_mono() {
        let mut w = header(8_000, 2, 8);
        w.extend(pcm(&[100, 300, -50, 50]));
        let mut d = WavDecoder::default();
        assert_eq!(d.push(&w).unwrap(), Some((8_000, vec![200, 0])));
    }

    /// A recorder with a device rate and an optional backlog that drains.
    #[derive(Clone)]
    struct Rec {
        rate: u32,
        heard: Arc<Mutex<Vec<f32>>>,
    }

    impl Out for Rec {
        fn rate(&self) -> u32 {
            self.rate
        }
        fn push(&mut self, s: &[f32]) {
            self.heard.lock().unwrap().extend(s);
        }
        fn queued(&self) -> usize {
            0
        }
    }

    fn run(open: Open, rate: u32, prebuffer: f64) -> (Vec<Event>, Vec<f32>) {
        let rec = Rec {
            rate,
            heard: Arc::default(),
        };
        let handle = rec.clone();
        let factory: OutFactory = Arc::new(move || Ok(Box::new(handle.clone()) as Box<dyn Out>));
        let events = Mutex::new(Vec::new());
        play(
            &factory,
            open,
            &AtomicBool::new(false),
            &|e| events.lock().unwrap().push(e),
            prebuffer,
        );
        let heard = rec.heard.lock().unwrap().clone();
        (events.into_inner().unwrap(), heard)
    }

    #[test]
    fn a_wav_is_resampled_to_the_device_and_reported_playing_then_ended() {
        // 100 samples at 8 kHz on a 16 kHz device: about twice as many out.
        let w = wav(8_000, &[1000; 100]);
        let (events, heard) = run(Box::new(move || Ok(whole(w))), 16_000, 0.0);
        assert_eq!(events, [Event::Playing, Event::Ended]);
        assert!((190..=200).contains(&heard.len()), "{}", heard.len());
        assert!(
            heard
                .iter()
                .skip(2)
                .all(|s| (*s - 1000. / 32768.).abs() < 1e-4)
        );
    }

    #[test]
    fn nothing_sounds_until_the_prebuffer_is_held_or_the_body_ends() {
        // 0.5 s at 1 kHz = 500 samples in 100-sample chunks, 0.3 s prebuffer.
        let samples = vec![500i16; 500];
        let mut parts = vec![header(1_000, 1, 1000)];
        parts.extend(pcm(&samples).chunks(200).map(<[u8]>::to_vec));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let spy = seen.clone();
        let mut parts = parts.into_iter();
        let source: Source = Box::new(move || match parts.next() {
            Some(p) => Next::Chunk(p),
            None => Next::End,
        });
        let rec = Rec {
            rate: 1_000,
            heard: Arc::default(),
        };
        let heard = rec.heard.clone();
        let factory: OutFactory = Arc::new(move || Ok(Box::new(rec.clone()) as Box<dyn Out>));
        play(
            &factory,
            Box::new(move || Ok(source)),
            &AtomicBool::new(false),
            &|e| spy.lock().unwrap().push((e, heard.lock().unwrap().len())),
            0.3,
        );
        let seen = seen.lock().unwrap().clone();
        // Playing was reported with at least the prebuffer already queued.
        assert_eq!(seen[0].0, Event::Playing);
        assert!(seen[0].1 >= 300, "{:?}", seen);
        assert_eq!(seen.last().unwrap().0, Event::Ended);
    }

    #[test]
    fn a_failure_before_any_sample_is_the_failure_and_after_one_the_audio_ends_early() {
        let (events, _) = run(Box::new(|| Err("naru-audio is down".into())), 16_000, 0.0);
        assert_eq!(events, [Event::Failed("naru-audio is down".into())]);

        let (events, _) = run(
            Box::new(|| Ok(whole(b"<html>nope</html>".to_vec()))),
            16_000,
            0.0,
        );
        assert_eq!(
            events,
            [Event::Failed("the audio did not arrive as a WAV".into())]
        );

        let mut sent = false;
        let w = wav(8_000, &[7; 50]);
        let source: Source = Box::new(move || {
            if std::mem::replace(&mut sent, true) {
                Next::Failed("connection reset".into())
            } else {
                Next::Chunk(w.clone())
            }
        });
        let (events, heard) = run(Box::new(move || Ok(source)), 8_000, 0.0);
        assert_eq!(events, [Event::Playing, Event::Ended]);
        assert!(!heard.is_empty());

        let source: Source = Box::new(|| Next::Failed("boom".into()));
        let (events, _) = run(Box::new(move || Ok(source)), 8_000, 0.0);
        assert_eq!(events, [Event::Failed("boom".into())]);
    }

    #[test]
    fn a_stop_reports_nothing_and_a_device_that_will_not_open_is_the_failure() {
        let rec = Rec {
            rate: 8_000,
            heard: Arc::default(),
        };
        let factory: OutFactory = Arc::new(move || Ok(Box::new(rec.clone()) as Box<dyn Out>));
        let stop = AtomicBool::new(true);
        let events = Mutex::new(Vec::new());
        play(
            &factory,
            Box::new(|| Ok(whole(wav(8_000, &[1; 10])))),
            &stop,
            &|e| events.lock().unwrap().push(e),
            0.0,
        );
        assert!(events.lock().unwrap().is_empty());

        let refused: OutFactory = Arc::new(|| Err("no output device".to_string()));
        let events = Mutex::new(Vec::new());
        play(
            &refused,
            Box::new(|| Ok(whole(wav(8_000, &[1; 10])))),
            &AtomicBool::new(false),
            &|e| events.lock().unwrap().push(e),
            0.0,
        );
        assert_eq!(
            events.into_inner().unwrap(),
            [Event::Failed("no output device".into())]
        );
    }
}
