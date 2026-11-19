//! A streaming linear resampler (task 2896, part B): mono f32 from one rate
//! to another, chunk by chunk, with no gap or repeat at a chunk boundary.
//! Linear is enough here: the destination is speech-to-text at 16 kHz, a
//! speaker, and the echo guard's reference.

pub struct Resampler {
    /// Input samples advanced per output sample.
    step: f64,
    /// Position of the next output sample, in input samples from the start
    /// of the current chunk (negative: between the last chunk's end and its
    /// first sample).
    pos: f64,
    /// The last input sample of the previous chunk.
    prev: f32,
}

impl Resampler {
    pub fn new(from: u32, to: u32) -> Resampler {
        Resampler {
            step: f64::from(from.max(1)) / f64::from(to.max(1)),
            pos: 0.0,
            prev: 0.0,
        }
    }

    /// Appends the resampled `input` to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        let n = input.len();
        if n == 0 {
            return;
        }
        // Sample i of the virtual sequence `prev, input...` (i = -1 is prev).
        let at = |i: i64| if i < 0 { self.prev } else { input[i as usize] };
        let end = (n - 1) as f64;
        let mut pos = self.pos;
        while pos < end {
            let i = pos.floor();
            let frac = (pos - i) as f32;
            let (a, b) = (at(i as i64), at(i as i64 + 1));
            out.push(a + (b - a) * frac);
            pos += self.step;
        }
        self.prev = input[n - 1];
        self.pos = pos - n as f64;
    }
}

/// s16 to f32 in -1..1.
pub fn to_f32(pcm: &[i16]) -> Vec<f32> {
    pcm.iter().map(|&s| f32::from(s) / 32768.0).collect()
}

/// f32 in -1..1 to s16, clipped.
pub fn to_i16(pcm: &[f32]) -> Vec<i16> {
    pcm.iter()
        .map(|&s| (s * 32768.0).round().clamp(-32768.0, 32767.0) as i16)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(from: u32, to: u32, chunks: &[Vec<f32>]) -> Vec<f32> {
        let mut r = Resampler::new(from, to);
        let mut out = Vec::new();
        for c in chunks {
            r.process(c, &mut out);
        }
        out
    }

    #[test]
    fn the_output_length_follows_the_rate_ratio() {
        let one = vec![0.25f32; 48_000];
        let down = run(48_000, 16_000, std::slice::from_ref(&one));
        assert!((down.len() as i64 - 16_000).abs() <= 2, "{}", down.len());
        let up = run(24_000, 48_000, &[vec![0.5f32; 24_000]]);
        assert!((up.len() as i64 - 48_000).abs() <= 2, "{}", up.len());
        assert!(down.iter().all(|&s| (s - 0.25).abs() < 1e-6));
    }

    #[test]
    fn chunking_does_not_change_the_result() {
        let ramp: Vec<f32> = (0..4800).map(|i| (i as f32 * 0.01).sin()).collect();
        let whole = run(44_100, 16_000, std::slice::from_ref(&ramp));
        let chunks: Vec<Vec<f32>> = ramp.chunks(333).map(<[f32]>::to_vec).collect();
        let pieces = run(44_100, 16_000, &chunks);
        assert_eq!(whole.len(), pieces.len());
        for (a, b) in whole.iter().zip(&pieces) {
            assert!((a - b).abs() < 1e-5);
        }
    }

    #[test]
    fn a_ramp_stays_a_ramp() {
        let ramp: Vec<f32> = (0..1000).map(|i| i as f32).collect();
        let out = run(2, 1, std::slice::from_ref(&ramp));
        // Every other input sample.
        for (i, s) in out.iter().enumerate() {
            assert!((s - (2 * i) as f32).abs() < 1e-3, "{i}: {s}");
        }
    }

    #[test]
    fn s16_round_trips_and_clips() {
        assert_eq!(
            to_i16(&to_f32(&[0, 1000, -1000, i16::MAX])),
            [0, 1000, -1000, i16::MAX]
        );
        assert_eq!(to_i16(&[2.0, -2.0]), [i16::MAX, i16::MIN]);
    }
}
