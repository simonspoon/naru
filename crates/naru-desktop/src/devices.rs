//! Which audio devices the app may open (task 2896, part B), and the cpal
//! implementation of [`crate::audio::Io`].
//!
//! **Device safety (a hard rule):** a debug build opens only the device named
//! exactly [`DEBUG_DEVICE`], for input and for output, and when it is absent
//! joining fails with an error and opens nothing: it never falls back to the
//! default (real) microphone or speakers. A release build uses the system
//! defaults. [`choose`] is that rule, pure.

use crate::audio::Io;
use crate::resample::{Resampler, to_f32, to_i16};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, Stream};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// The only device a debug build opens.
pub const DEBUG_DEVICE: &str = "BlackHole 2ch";

/// The STT and echo-reference rate (naru-audio's live protocol).
pub const WIRE_RATE: u32 = 16_000;

/// What to open.
#[derive(Debug, PartialEq, Eq)]
pub enum Pick {
    /// The system default (release builds only).
    Default,
    /// The device with exactly this name.
    Named(String),
}

/// The device rule: a debug build (`debug`) needs a device named exactly
/// [`DEBUG_DEVICE`] among `names` and says why when there is none; a release
/// build takes the default. `kind` is "input" or "output", for the message.
pub fn choose(debug: bool, kind: &str, names: &[String]) -> Result<Pick, String> {
    if !debug {
        return Ok(Pick::Default);
    }
    if names.iter().any(|n| n == DEBUG_DEVICE) {
        Ok(Pick::Named(DEBUG_DEVICE.to_string()))
    } else {
        Err(format!(
            "no {kind} device named \"{DEBUG_DEVICE}\": a debug build opens only that device \
             (never the default microphone or speakers), so nothing was opened"
        ))
    }
}

/// Opens capture and playback under the rule above, for this build.
pub fn open_default() -> Result<Box<dyn Io>, String> {
    open(cfg!(debug_assertions))
}

fn open(debug: bool) -> Result<Box<dyn Io>, String> {
    let host = cpal::default_host();
    let names = |input: bool| -> Vec<String> {
        let devices = if input {
            host.input_devices().map(|d| d.collect::<Vec<_>>())
        } else {
            host.output_devices().map(|d| d.collect::<Vec<_>>())
        };
        devices
            .unwrap_or_default()
            .iter()
            .filter_map(|d| d.name().ok())
            .collect()
    };
    // Both are decided before either is opened.
    let input = choose(debug, "input", &names(true))?;
    let output = choose(debug, "output", &names(false))?;
    let find = |pick: Pick, input: bool| -> Result<cpal::Device, String> {
        match pick {
            Pick::Default => if input {
                host.default_input_device()
            } else {
                host.default_output_device()
            }
            .ok_or_else(|| "no default audio device".to_string()),
            Pick::Named(name) => {
                let mut devices: Vec<cpal::Device> = if input {
                    host.input_devices().map_err(|e| e.to_string())?.collect()
                } else {
                    host.output_devices().map_err(|e| e.to_string())?.collect()
                };
                devices
                    .drain(..)
                    .find(|d| d.name().ok().as_deref() == Some(name.as_str()))
                    .ok_or_else(|| format!("device \"{name}\" went away"))
            }
        }
    };
    let (in_dev, out_dev) = (find(input, true)?, find(output, false)?);
    CpalIo::new(&in_dev, &out_dev).map(|io| Box::new(io) as Box<dyn Io>)
}

struct Play {
    queue: VecDeque<f32>,
    /// Frames actually played (not underruns) since the last reset.
    played: u64,
    rate: u32,
    /// What was played, at [`WIRE_RATE`]: the echo reference.
    reference: Vec<i16>,
    ref_rs: Resampler,
    /// Resamples the chunks of one speak into the output rate.
    in_rs: Option<(u32, Resampler)>,
}

pub struct CpalIo {
    _input: Stream,
    _output: Stream,
    captured: Arc<Mutex<Vec<i16>>>,
    play: Arc<Mutex<Play>>,
}

fn input_stream<T>(
    dev: &cpal::Device,
    config: &cpal::StreamConfig,
    sink: Arc<Mutex<Vec<i16>>>,
) -> Result<Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels).max(1);
    let mut rs = Resampler::new(config.sample_rate.0, WIRE_RATE);
    dev.build_input_stream(
        config,
        move |data: &[T], _| {
            let mono: Vec<f32> = data
                .chunks(channels)
                .map(|f| f.iter().map(|&s| f32::from_sample(s)).sum::<f32>() / channels as f32)
                .collect();
            let mut out = Vec::new();
            rs.process(&mono, &mut out);
            sink.lock().unwrap().extend(to_i16(&out));
        },
        |e| eprintln!("naru-desktop: capture stream: {e}"),
        None,
    )
    .map_err(|e| e.to_string())
}

fn output_stream<T>(
    dev: &cpal::Device,
    config: &cpal::StreamConfig,
    play: Arc<Mutex<Play>>,
) -> Result<Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels).max(1);
    dev.build_output_stream(
        config,
        move |data: &mut [T], _| {
            let mut p = play.lock().unwrap();
            let mut heard = Vec::with_capacity(data.len() / channels);
            for frame in data.chunks_mut(channels) {
                let s = match p.queue.pop_front() {
                    Some(s) => {
                        p.played += 1;
                        heard.push(s);
                        s
                    }
                    None => 0.0,
                };
                frame.fill(T::from_sample(s));
            }
            if !heard.is_empty() {
                let mut out = Vec::new();
                p.ref_rs.process(&heard, &mut out);
                p.reference.extend(to_i16(&out));
            }
        },
        |e| eprintln!("naru-desktop: playback stream: {e}"),
        None,
    )
    .map_err(|e| e.to_string())
}

impl CpalIo {
    fn new(input: &cpal::Device, output: &cpal::Device) -> Result<CpalIo, String> {
        let in_cfg = input.default_input_config().map_err(|e| e.to_string())?;
        let out_cfg = output.default_output_config().map_err(|e| e.to_string())?;
        let captured = Arc::new(Mutex::new(Vec::new()));
        let rate = out_cfg.sample_rate().0;
        let play = Arc::new(Mutex::new(Play {
            queue: VecDeque::new(),
            played: 0,
            rate,
            reference: Vec::new(),
            ref_rs: Resampler::new(rate, WIRE_RATE),
            in_rs: None,
        }));
        let in_stream = match in_cfg.sample_format() {
            SampleFormat::F32 => input_stream::<f32>(input, &in_cfg.config(), captured.clone()),
            SampleFormat::I16 => input_stream::<i16>(input, &in_cfg.config(), captured.clone()),
            SampleFormat::U16 => input_stream::<u16>(input, &in_cfg.config(), captured.clone()),
            f => Err(format!("unsupported input sample format {f:?}")),
        }?;
        let out_stream = match out_cfg.sample_format() {
            SampleFormat::F32 => output_stream::<f32>(output, &out_cfg.config(), play.clone()),
            SampleFormat::I16 => output_stream::<i16>(output, &out_cfg.config(), play.clone()),
            SampleFormat::U16 => output_stream::<u16>(output, &out_cfg.config(), play.clone()),
            f => Err(format!("unsupported output sample format {f:?}")),
        }?;
        eprintln!(
            "naru-desktop: capture device \"{}\" {} Hz {} ch; playback device \"{}\" {} Hz {} ch",
            input.name().unwrap_or_default(),
            in_cfg.sample_rate().0,
            in_cfg.channels(),
            output.name().unwrap_or_default(),
            out_cfg.sample_rate().0,
            out_cfg.channels(),
        );
        in_stream.play().map_err(|e| e.to_string())?;
        out_stream.play().map_err(|e| e.to_string())?;
        Ok(CpalIo {
            _input: in_stream,
            _output: out_stream,
            captured,
            play,
        })
    }
}

impl Io for CpalIo {
    fn captured(&mut self) -> Vec<i16> {
        std::mem::take(&mut *self.captured.lock().unwrap())
    }

    fn play(&mut self, pcm: &[i16], rate: u32) {
        let mut p = self.play.lock().unwrap();
        let out_rate = p.rate;
        if p.in_rs.as_ref().is_none_or(|(r, _)| *r != rate) {
            p.in_rs = Some((rate, Resampler::new(rate, out_rate)));
        }
        let mut out = Vec::new();
        if let Some((_, rs)) = p.in_rs.as_mut() {
            rs.process(&to_f32(pcm), &mut out);
        }
        p.queue.extend(out);
    }

    fn played_reference(&mut self) -> Vec<i16> {
        std::mem::take(&mut self.play.lock().unwrap().reference)
    }

    fn queued(&self) -> usize {
        self.play.lock().unwrap().queue.len()
    }

    fn played_secs(&self) -> f64 {
        let p = self.play.lock().unwrap();
        p.played as f64 / f64::from(p.rate)
    }

    fn reset(&mut self) {
        let mut p = self.play.lock().unwrap();
        p.queue.clear();
        p.played = 0;
        p.in_rs = None;
        p.ref_rs = Resampler::new(p.rate, WIRE_RATE);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(of: &[&str]) -> Vec<String> {
        of.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_debug_build_opens_only_blackhole_2ch_exactly() {
        let all = names(&["MacBook Pro Microphone", "BlackHole 2ch", "BlackHole 16ch"]);
        assert_eq!(
            choose(true, "input", &all),
            Ok(Pick::Named("BlackHole 2ch".into()))
        );
        // Absent: an error, never the default, whatever else is there.
        for without in [
            names(&["MacBook Pro Microphone", "BlackHole 16ch"]),
            names(&["blackhole 2ch", "BlackHole 2ch "]),
            names(&[]),
        ] {
            let err = choose(true, "output", &without).unwrap_err();
            assert!(
                err.contains("BlackHole 2ch") && err.contains("output"),
                "{err}"
            );
            assert!(err.contains("nothing was opened"), "{err}");
        }
    }

    #[test]
    fn a_release_build_takes_the_defaults() {
        assert_eq!(choose(false, "input", &names(&[])), Ok(Pick::Default));
        assert_eq!(
            choose(false, "output", &names(&["BlackHole 2ch"])),
            Ok(Pick::Default)
        );
    }
}
