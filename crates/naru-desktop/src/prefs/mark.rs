//! The Appearance tab's mark previews (naru task 2963): the built-in skins
//! drawn as the web draws them in `AppearanceSection.tsx` (a `NaruMark` per
//! skin cycling idle, hearing, speaking, thinking and paused two seconds each
//! on one shared clock).
//!
//! The pure halves are ports, unit tested here: `liveMark.ts` (`PALETTES`,
//! `BRAND_IDLE`, `markFrame`, `levelFromRms`), `liveBand.ts::simEnvelope`,
//! `markSkinFrames.ts` (`faceFrame`, `blobFrame`, `blobPath`, `previewState`,
//! `previewMicRms`) and the three painters in `components/markSkins/`. Each
//! painter becomes a function from the clock to a list of shapes in the
//! 64x64 viewBox ([`scene`]); [`mark`] paints that list with `PathBuilder`.
//!
//! Differences from the web, all in how the picture is drawn, not what it
//! shows: a frame is the mode's target, with no easing from the previous frame
//! (so a state change snaps instead of gliding), the mic level is not smoothed,
//! the radial gradients of the face and the blob are three nested fills, the
//! glow is a few translucent rings instead of a drop-shadow, and a line has
//! butt caps. A custom skin is an HTML document the web runs in a sandboxed
//! iframe; GPUI has no such view, so its preview is a plain tile.

use gpui::{
    App, Bounds, Hsla, IntoElement, PathBuilder, Pixels, Rgba, Styled, Window, canvas, point, px,
};

/// A colour: r, g, b in 0..255 and alpha in 0..1.
pub type Color = [f32; 4];
/// A point in the mark's 64x64 viewBox.
pub type Pt = (f32, f32);

/// `liveMark.ts::MarkMode`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Idle,
    Hear,
    Speak,
    Think,
    Paused,
}

impl Mode {
    pub fn name(self) -> &'static str {
        match self {
            Mode::Idle => "idle",
            Mode::Hear => "hearing",
            Mode::Speak => "speaking",
            Mode::Think => "thinking",
            Mode::Paused => "paused",
        }
    }
}

/// `PREVIEW_STATES`, in the web's order.
pub const PREVIEW_MODES: [Mode; 5] = [
    Mode::Idle,
    Mode::Hear,
    Mode::Speak,
    Mode::Think,
    Mode::Paused,
];
/// Seconds each preview state is shown (`PREVIEW_SECONDS`).
pub const PREVIEW_SECONDS: f32 = 2.;

/// `previewState`: the preview's mode at clock `t` seconds.
pub fn preview_mode(t: f32) -> Mode {
    let i = (t.max(0.) / PREVIEW_SECONDS).floor() as usize % PREVIEW_MODES.len();
    PREVIEW_MODES[i]
}

/// `previewMicRms`: a made-up raw microphone RMS for the hearing preview.
pub fn preview_mic_rms(t: f32) -> f32 {
    0.01 + 0.11 * (0.5 + 0.5 * (t * 6.3).sin() * (t * 1.7 + 0.6).sin())
}

/// `levelFromRms`: raw RMS to a 0..1 drawing level.
pub fn level_from_rms(rms: f32) -> f32 {
    if rms.is_nan() || rms <= 0.004 {
        0.
    } else {
        (rms.sqrt() * 2.).min(1.)
    }
}

/// `simEnvelope`: the simulated speaking envelope (no playback to tap here).
pub fn sim_envelope(t: f32) -> f32 {
    let phrase = ((t * 0.34).sin() * 0.5 + 0.42).max(0.);
    let syll = 0.5 + 0.5 * (t * 11.3).sin();
    let syll2 = 0.5 + 0.5 * (t * 7.1 + 1.4).sin();
    (phrase * (0.35 + 0.5 * syll * syll2 + 0.15 * (t * 23.).sin())).min(1.)
}

/// The level a mode is drawn with at clock `t`, as the preview feeds it: the
/// made-up mic while hearing, the simulated envelope while speaking.
pub fn preview_level(mode: Mode, t: f32) -> f32 {
    match mode {
        Mode::Hear => level_from_rms(preview_mic_rms(t)),
        Mode::Speak => 0.35 + 0.65 * sim_envelope(t * 1.7),
        _ => 0.,
    }
}

/// A palette: four bar colours, outer to centre, and the glow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub bars: [[f32; 3]; 4],
    pub glow: [f32; 3],
}

fn hex(h: u32) -> [f32; 3] {
    [
        ((h >> 16) & 255) as f32,
        ((h >> 8) & 255) as f32,
        (h & 255) as f32,
    ]
}

/// `paletteFor(mode, brandIdle = true)`: the previews pass `brandIdle`, so
/// idle and paused wear the favicon's colours.
pub fn palette_for(mode: Mode) -> Palette {
    let p = |bars: [u32; 4], glow: u32| Palette {
        bars: bars.map(hex),
        glow: hex(glow),
    };
    match mode {
        Mode::Idle | Mode::Paused => p([0x8a2bff, 0xff2bd6, 0x2b8aff, 0x29e6ff], 0x29e6ff),
        Mode::Hear => p([0x1f7fff, 0x1fb6ff, 0x29e6ff, 0xb8f6ff], 0x29e6ff),
        Mode::Speak => p([0xff5a3c, 0xff8a2b, 0xffb02b, 0xffe2a8], 0xffa02b),
        Mode::Think => p([0x6a2bff, 0x8a4bff, 0xb06bff, 0xe6d1ff], 0xb06bff),
    }
}

/// `GLOW_ALPHA`.
pub const GLOW_ALPHA: f32 = 0xaa as f32 / 255.;

/// The favicon's bar index to palette slot (`BAR_SLOT`).
const BAR_SLOT: [usize; 7] = [0, 1, 2, 3, 2, 1, 0];

fn clamp01(v: f32) -> f32 {
    v.clamp(0., 1.)
}

// --- Waveform ---------------------------------------------------------------

/// What the waveform draws: `liveMark.ts::MarkFrame`.
#[derive(Clone, Debug, PartialEq)]
pub struct WaveFrame {
    pub scale: f32,
    pub glow: f32,
    pub bars: [f32; 7],
    pub core: f32,
    pub opacity: f32,
}

/// `shimmer`: the thinking highlight sweeping across the bars.
fn shimmer(t: f32, i: usize) -> f32 {
    let ph = ((t * 1.4) % 2.2) - i as f32 * 0.18;
    0.55 + 0.45 * (-((ph - 0.1) * 4.).powi(2)).exp()
}

/// `markFrame`.
pub fn wave_frame(mode: Mode, time: f32, lv: f32, reduced: bool) -> WaveFrame {
    let t = if reduced { time * 0.5 } else { time };
    let level = clamp01(lv);
    let bars = |f: &dyn Fn(usize) -> f32| -> [f32; 7] { std::array::from_fn(f) };
    match mode {
        Mode::Paused => WaveFrame {
            scale: 0.9,
            glow: 0.,
            bars: [0.6; 7],
            core: 0.35,
            opacity: 0.5,
        },
        Mode::Hear => WaveFrame {
            scale: 0.86 + 0.3 * level,
            glow: level,
            bars: bars(&|i| {
                0.45 + 0.55 * (level * (0.7 + 0.6 * (t * 9. + i as f32 * 1.7).sin().abs())).min(1.)
            }),
            core: 1.,
            opacity: 1.,
        },
        Mode::Speak => WaveFrame {
            scale: 0.88 + 0.26 * level,
            glow: level,
            bars: bars(&|i| {
                0.55 + 0.45 * (level * (0.8 + 0.4 * (t * 7. - i as f32 * 0.9).sin())).min(1.)
            }),
            core: 1.,
            opacity: 1.,
        },
        Mode::Think => WaveFrame {
            scale: 0.95 + 0.03 * (t * 3.).sin(),
            glow: 0.45 + 0.25 * (t * 3.).sin(),
            bars: bars(&|i| shimmer(t, i)),
            core: 1.,
            opacity: 1.,
        },
        Mode::Idle => WaveFrame {
            scale: 0.9 + 0.05 * (t * 1.6).sin(),
            glow: 0.,
            bars: [1.; 7],
            core: 0.35,
            opacity: 1.,
        },
    }
}

// --- Face -------------------------------------------------------------------

/// One blink's length, seconds.
const BLINK_SECONDS: f32 = 0.12;
const BLINK_GAPS: [f32; 8] = [3.1, 4.6, 2.6, 5.4, 3.8, 2.9, 5.9, 4.1];

/// `blinkLid`: how shut a blink has the eyes at clock `t`, 0 open .. 1 closed.
pub fn blink_lid(t: f32) -> f32 {
    let cycle: f32 = BLINK_GAPS.iter().sum();
    let mut u = ((t % cycle) + cycle) % cycle;
    for gap in BLINK_GAPS {
        if u < gap {
            let into = u - (gap - BLINK_SECONDS);
            return if into > 0. {
                (std::f32::consts::PI * into / BLINK_SECONDS).sin()
            } else {
                0.
            };
        }
        u -= gap;
    }
    0.
}

/// `FaceFrame`.
#[derive(Clone, Debug, PartialEq)]
pub struct FaceFrame {
    pub scale: f32,
    pub opacity: f32,
    pub glow: f32,
    pub tilt: f32,
    pub gaze_x: f32,
    pub gaze_y: f32,
    pub eye_open: f32,
    pub eye_size: f32,
    pub brow_lift: f32,
    pub brow_tilt: f32,
    pub mouth_open: f32,
    pub smile: f32,
    pub mouth_width: f32,
}

/// `faceFrame`.
pub fn face_frame(mode: Mode, time: f32, lv: f32, reduced: bool) -> FaceFrame {
    let t = if reduced { time * 0.5 } else { time };
    let level = clamp01(lv);
    let blink = blink_lid(t);
    let breathe = (t * 1.6).sin();
    let base = FaceFrame {
        scale: 0.92 + 0.03 * breathe,
        opacity: 1.,
        glow: 0.,
        tilt: 1.5 * (t * 0.5).sin(),
        gaze_x: 0.8 * (t * 0.37).sin(),
        gaze_y: 0.4 * (t * 0.29).sin(),
        eye_open: 1. - blink,
        eye_size: 1.,
        brow_lift: 0.,
        brow_tilt: 0.,
        mouth_open: 0.,
        smile: 0.45,
        mouth_width: 1.,
    };
    match mode {
        Mode::Paused => FaceFrame {
            scale: 0.9,
            opacity: 0.5,
            tilt: 0.,
            gaze_x: 0.,
            gaze_y: 1.,
            eye_open: 0.4,
            smile: 0.1,
            ..base
        },
        Mode::Hear => FaceFrame {
            scale: 0.95 + 0.12 * level,
            glow: level,
            tilt: -6. + 2. * level * (t * 5.).sin(),
            gaze_x: -1.2,
            gaze_y: -0.3,
            eye_size: 1.18,
            brow_lift: -3. - 1.5 * level,
            smile: 0.3,
            mouth_width: 0.8,
            ..base
        },
        Mode::Speak => {
            let open = clamp01(0.12 + 0.88 * level * (0.75 + 0.25 * (t * 13.).sin()));
            FaceFrame {
                scale: 0.93 + 0.1 * level,
                glow: level,
                tilt: 2. * (t * 2.2).sin(),
                eye_size: 1.05,
                brow_lift: -1.5 * level,
                mouth_open: open,
                smile: 0.35,
                mouth_width: 1. - 0.15 * open,
                ..base
            }
        }
        Mode::Think => FaceFrame {
            scale: 0.95 + 0.03 * (t * 3.).sin(),
            glow: 0.45 + 0.25 * (t * 3.).sin(),
            tilt: 4. + 2. * (t * 0.7).sin(),
            gaze_x: 2.6 + 0.9 * (t * 0.9).sin(),
            gaze_y: -2.6 + 0.6 * (t * 1.3).sin(),
            brow_lift: -1.5,
            brow_tilt: 12.,
            smile: -0.1,
            mouth_width: 0.55,
            ..base
        },
        Mode::Idle => base,
    }
}

// --- Blob -------------------------------------------------------------------

/// How many radii the blob's outline is drawn through.
pub const BLOB_POINTS: usize = 8;
/// The blob's resting radius, viewBox units.
pub const BLOB_RADIUS: f32 = 22.;

/// `BlobFrame`.
#[derive(Clone, Debug, PartialEq)]
pub struct BlobFrame {
    pub scale: f32,
    pub opacity: f32,
    pub glow: f32,
    /// Degrees a second.
    pub spin: f32,
    pub radii: [f32; BLOB_POINTS],
}

/// `blobFrame`.
pub fn blob_frame(mode: Mode, time: f32, lv: f32, reduced: bool) -> BlobFrame {
    let speed = if reduced { 0.5 } else { 1. };
    let t = time * speed;
    let level = clamp01(lv);
    let radii =
        |f: &dyn Fn(f32) -> f32| -> [f32; BLOB_POINTS] { std::array::from_fn(|i| f(i as f32)) };
    let n = BLOB_POINTS as f32;
    match mode {
        Mode::Paused => BlobFrame {
            scale: 0.9,
            opacity: 0.5,
            glow: 0.,
            spin: 0.,
            radii: radii(&|i| 1. - 0.04 * (i * 2. * std::f32::consts::PI / n).cos()),
        },
        Mode::Hear | Mode::Speak => {
            let fast = if mode == Mode::Hear { 1. } else { 0.8 };
            let amp = 0.04 + 0.16 * level;
            BlobFrame {
                scale: 0.9 + 0.2 * level,
                opacity: 1.,
                glow: level,
                spin: 8. * speed,
                radii: radii(&|i| {
                    1. + amp
                        * (0.6 * (t * 7. * fast + i * 1.9).sin()
                            + 0.4 * (t * 11.3 * fast - i * 2.7).sin())
                }),
            }
        }
        Mode::Think => BlobFrame {
            scale: 0.95 + 0.03 * (t * 3.).sin(),
            opacity: 1.,
            glow: 0.45 + 0.25 * (t * 3.).sin(),
            spin: 24. * speed,
            radii: radii(&|i| 1. + 0.07 * (t * 2. + i * 4. * std::f32::consts::PI / n).sin()),
        },
        Mode::Idle => BlobFrame {
            scale: 0.9 + 0.05 * (t * 1.6).sin(),
            opacity: 1.,
            glow: 0.,
            spin: 4. * speed,
            radii: radii(&|i| {
                1. + 0.035 * (t * 1.1 + i * 2.3).sin() + 0.02 * (t * 0.7 - i * 1.3).sin()
            }),
        },
    }
}

/// `blobPath`, sampled: a closed smooth outline (a Catmull-Rom spline written
/// as cubic Beziers, each cut into `STEPS` segments) through `radii` spread
/// evenly round (`cx`, `cy`), starting at `rotate` degrees.
pub fn blob_points(radii: &[f32], cx: f32, cy: f32, r: f32, rotate: f32) -> Vec<Pt> {
    const STEPS: usize = 6;
    let n = radii.len();
    let a0 = rotate.to_radians();
    let pts: Vec<Pt> = radii
        .iter()
        .enumerate()
        .map(|(i, k)| {
            let a = a0 + i as f32 * 2. * std::f32::consts::PI / n as f32;
            (cx + r * k * a.cos(), cy + r * k * a.sin())
        })
        .collect();
    let mut out = Vec::with_capacity(n * STEPS);
    for i in 0..n {
        let p0 = pts[(i + n - 1) % n];
        let p1 = pts[i];
        let p2 = pts[(i + 1) % n];
        let p3 = pts[(i + 2) % n];
        let c1 = (p1.0 + (p2.0 - p0.0) / 6., p1.1 + (p2.1 - p0.1) / 6.);
        let c2 = (p2.0 - (p3.0 - p1.0) / 6., p2.1 - (p3.1 - p1.1) / 6.);
        for s in 0..STEPS {
            out.push(cubic(p1, c1, c2, p2, s as f32 / STEPS as f32));
        }
    }
    out
}

fn cubic(p0: Pt, c1: Pt, c2: Pt, p1: Pt, t: f32) -> Pt {
    let u = 1. - t;
    let w = [u * u * u, 3. * u * u * t, 3. * u * t * t, t * t * t];
    (
        w[0] * p0.0 + w[1] * c1.0 + w[2] * c2.0 + w[3] * p1.0,
        w[0] * p0.1 + w[1] * c1.1 + w[2] * c2.1 + w[3] * p1.1,
    )
}

fn quad(p0: Pt, c: Pt, p1: Pt, t: f32) -> Pt {
    let u = 1. - t;
    (
        u * u * p0.0 + 2. * u * t * c.0 + t * t * p1.0,
        u * u * p0.1 + 2. * u * t * c.1 + t * t * p1.1,
    )
}

// --- Shapes -----------------------------------------------------------------

/// One shape of a frame, in viewBox units.
#[derive(Clone, Debug, PartialEq)]
pub enum Prim {
    Fill {
        pts: Vec<Pt>,
        color: Color,
    },
    Stroke {
        pts: Vec<Pt>,
        width: f32,
        color: Color,
        closed: bool,
    },
}

/// A frame: the shapes plus the host svg's scale, opacity and glow.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub prims: Vec<Prim>,
    pub scale: f32,
    pub opacity: f32,
    pub glow: f32,
    pub glow_rgb: [f32; 3],
}

fn rotate(p: Pt, deg: f32, about: Pt) -> Pt {
    let (s, c) = deg.to_radians().sin_cos();
    let (x, y) = (p.0 - about.0, p.1 - about.1);
    (about.0 + x * c - y * s, about.1 + x * s + y * c)
}

fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32, rot: f32) -> Vec<Pt> {
    (0..28)
        .map(|i| {
            let a = i as f32 * std::f32::consts::TAU / 28.;
            rotate((cx + rx * a.cos(), cy + ry * a.sin()), rot, (cx, cy))
        })
        .collect()
}

fn scaled(pts: &[Pt], k: f32, about: Pt) -> Vec<Pt> {
    pts.iter()
        .map(|p| (about.0 + (p.0 - about.0) * k, about.1 + (p.1 - about.1) * k))
        .collect()
}

fn rgb(c: [f32; 3], a: f32) -> Color {
    [c[0], c[1], c[2], a]
}

const SHADOW: [f32; 3] = [7., 3., 15.];
const INK: [f32; 3] = [20., 10., 38.];
const WHITE: [f32; 3] = [255., 255., 255.];

/// The favicon's bars (x, y1, y2).
const BARS: [(f32, f32, f32); 7] = [
    (8., 28., 36.),
    (16., 21., 43.),
    (24., 14., 50.),
    (32., 8., 56.),
    (40., 14., 50.),
    (48., 21., 43.),
    (56., 28., 36.),
];

/// The three built-in skin ids, the picker's order.
pub fn is_builtin(skin: &str) -> bool {
    matches!(skin, "waveform" | "face" | "blob")
}

/// One frame of built-in skin `skin` at clock `t`, in `mode` at `level`.
/// `None` for anything that is not a built-in skin.
pub fn scene(skin: &str, mode: Mode, t: f32, level: f32, reduced: bool) -> Option<Scene> {
    scene_with(skin, mode, t, level, reduced, palette_for(mode))
}

/// [`scene`] wearing `pal` instead of the mode's own palette.
pub fn scene_with(
    skin: &str,
    mode: Mode,
    t: f32,
    level: f32,
    reduced: bool,
    pal: Palette,
) -> Option<Scene> {
    match skin {
        "waveform" => {
            let f = wave_frame(mode, t, level, reduced);
            let mut prims = Vec::new();
            for (i, (x, y1, y2)) in BARS.iter().enumerate() {
                let s = f.bars[i];
                let seg = vec![(*x, 32. + (y1 - 32.) * s), (*x, 32. + (y2 - 32.) * s)];
                let slot = pal.bars[BAR_SLOT[i]];
                prims.push(Prim::Stroke {
                    pts: seg.clone(),
                    width: 6.,
                    color: rgb(SHADOW, 0.55),
                    closed: false,
                });
                prims.push(Prim::Stroke {
                    pts: seg.clone(),
                    width: 4.,
                    color: rgb(slot, 1.),
                    closed: false,
                });
                prims.push(Prim::Stroke {
                    pts: seg,
                    width: 1.2,
                    color: rgb([241., 230., 255.], f.core),
                    closed: false,
                });
            }
            Some(Scene {
                prims,
                scale: f.scale,
                opacity: f.opacity,
                glow: f.glow,
                glow_rgb: pal.glow,
            })
        }
        "face" => {
            let f = face_frame(mode, t, level, reduced);
            let (edge, mid, light) = (pal.bars[1], pal.bars[2], pal.bars[3]);
            let mut head = vec![Prim::Stroke {
                pts: ellipse(32., 33., 25., 25., 0.),
                width: 3.,
                color: rgb(SHADOW, 0.5),
                closed: true,
            }];
            // The radial gradient (light centre, up and left of the middle) as
            // three nested fills.
            let body = ellipse(32., 33., 25., 25., 0.);
            head.push(Prim::Fill {
                pts: body.clone(),
                color: rgb(edge, 1.),
            });
            head.push(Prim::Fill {
                pts: scaled(&body, 0.72, (28., 29.)),
                color: rgb(mid, 1.),
            });
            head.push(Prim::Fill {
                pts: scaled(&body, 0.38, (26., 26.)),
                color: rgb(light, 1.),
            });
            head.push(Prim::Fill {
                pts: ellipse(23., 20., 8., 4.5, -28.),
                color: rgb(WHITE, 0.28),
            });
            for x in [23., 41.] {
                let (cx, cy) = (x + f.gaze_x, 30. + f.gaze_y);
                let ry = (5. * f.eye_size * f.eye_open).max(0.6);
                head.push(Prim::Fill {
                    pts: ellipse(cx, cy, 3.6 * f.eye_size, ry, 0.),
                    color: rgb(INK, 1.),
                });
                let glint = (f.eye_open * 1.4 - 0.4).max(0.);
                head.push(Prim::Fill {
                    pts: ellipse(
                        x + f.gaze_x + 1.2 * f.eye_size,
                        30. + f.gaze_y - 1.8 * f.eye_size * f.eye_open,
                        1.2,
                        1.2,
                        0.,
                    ),
                    color: rgb(WHITE, glint),
                });
            }
            let brow_y = 30. - 9. - 2. * (f.eye_size - 1.) * 5. + f.brow_lift;
            for (i, x) in [23., 41.].into_iter().enumerate() {
                let lift = if i == 0 { -0.12 * f.brow_tilt } else { 0. };
                let angle = if i == 0 {
                    -f.brow_tilt
                } else {
                    0.4 * f.brow_tilt
                };
                let y = brow_y + lift;
                head.push(Prim::Stroke {
                    pts: vec![
                        rotate((x - 4., y), angle, (x, y)),
                        rotate((x + 4., y), angle, (x, y)),
                    ],
                    width: 2.2,
                    color: rgb(INK, 1.),
                    closed: false,
                });
            }
            let half = 6. * f.mouth_width;
            let corner = 43. - 2.5 * f.smile;
            let upper = 43. + 3. * f.smile;
            let lower = upper + 14. * f.mouth_open;
            let (l, r) = ((32. - half, corner), (32. + half, corner));
            let mut mouth: Vec<Pt> = (0..8)
                .map(|s| quad(l, (32., upper), r, s as f32 / 8.))
                .collect();
            mouth.extend((0..8).map(|s| quad(r, (32., lower), l, s as f32 / 8.)));
            head.push(Prim::Fill {
                pts: mouth.clone(),
                color: rgb(INK, 1.),
            });
            head.push(Prim::Stroke {
                pts: mouth,
                width: 2.2,
                color: rgb(INK, 1.),
                closed: true,
            });
            let prims = head
                .into_iter()
                .map(|p| match p {
                    Prim::Fill { pts, color } => Prim::Fill {
                        pts: pts
                            .into_iter()
                            .map(|q| rotate(q, f.tilt, (32., 36.)))
                            .collect(),
                        color,
                    },
                    Prim::Stroke {
                        pts,
                        width,
                        color,
                        closed,
                    } => Prim::Stroke {
                        pts: pts
                            .into_iter()
                            .map(|q| rotate(q, f.tilt, (32., 36.)))
                            .collect(),
                        width,
                        color,
                        closed,
                    },
                })
                .collect();
            Some(Scene {
                prims,
                scale: f.scale,
                opacity: f.opacity,
                glow: f.glow,
                glow_rgb: pal.glow,
            })
        }
        "blob" => {
            let f = blob_frame(mode, t, level, reduced);
            let angle = (f.spin * t) % 360.;
            let outline = blob_points(&f.radii, 32., 32., BLOB_RADIUS, angle);
            let mut rev = f.radii;
            rev.reverse();
            let core = blob_points(&rev, 33., 34., BLOB_RADIUS * 0.55, -angle * 1.5);
            let (edge, mid, light) = (pal.bars[0], pal.bars[2], pal.bars[3]);
            let prims = vec![
                Prim::Stroke {
                    pts: outline.clone(),
                    width: 3.,
                    color: rgb(SHADOW, 0.45),
                    closed: true,
                },
                Prim::Fill {
                    pts: outline.clone(),
                    color: rgb(edge, 1.),
                },
                Prim::Fill {
                    pts: scaled(&outline, 0.7, (29., 28.)),
                    color: rgb(mid, 1.),
                },
                Prim::Fill {
                    pts: scaled(&outline, 0.4, (27., 26.)),
                    color: rgb(light, 1.),
                },
                Prim::Fill {
                    pts: core,
                    color: rgb(light, 0.35),
                },
                Prim::Fill {
                    pts: ellipse(24., 21., 6.5, 3.6, -30.),
                    color: rgb(WHITE, 0.32),
                },
            ];
            Some(Scene {
                prims,
                scale: f.scale,
                opacity: f.opacity,
                glow: f.glow,
                glow_rgb: pal.glow,
            })
        }
        _ => None,
    }
}

fn hsla(c: Color, opacity: f32) -> Hsla {
    Rgba {
        r: c[0] / 255.,
        g: c[1] / 255.,
        b: c[2] / 255.,
        a: (c[3] * opacity).clamp(0., 1.),
    }
    .into()
}

/// Paints `scene` into `bounds` (the 64x64 viewBox, scaled about its centre).
fn paint(scene: &Scene, bounds: Bounds<Pixels>, window: &mut Window) {
    let size = f32::from(bounds.size.width.min(bounds.size.height));
    let unit = size / 64.;
    let at = |p: Pt| {
        let (x, y) = (
            32. + (p.0 - 32.) * scene.scale,
            32. + (p.1 - 32.) * scene.scale,
        );
        point(
            bounds.origin.x + px(x * unit),
            bounds.origin.y + px(y * unit),
        )
    };
    // The glow: a few translucent rings behind the mark.
    if scene.glow > 0.01 {
        let reach = 3. + 9. * scene.glow;
        for k in 1..=3 {
            let r = (24. * scene.scale + reach * k as f32 / 3.) * unit;
            let alpha = GLOW_ALPHA * scene.glow.min(1.) * 0.16 * scene.opacity;
            let mut path = PathBuilder::fill();
            let ring: Vec<_> = ellipse(32., 32., r / unit, r / unit, 0.)
                .into_iter()
                .map(|p| {
                    point(
                        bounds.origin.x + px(p.0 * unit),
                        bounds.origin.y + px(p.1 * unit),
                    )
                })
                .collect();
            path.add_polygon(&ring, true);
            if let Ok(path) = path.build() {
                window.paint_path(path, hsla(rgb(scene.glow_rgb, alpha), 1.));
            }
        }
    }
    for prim in &scene.prims {
        match prim {
            Prim::Fill { pts, color } => {
                if color[3] <= 0. || pts.len() < 3 {
                    continue;
                }
                let pts: Vec<_> = pts.iter().map(|p| at(*p)).collect();
                let mut path = PathBuilder::fill();
                path.add_polygon(&pts, true);
                if let Ok(path) = path.build() {
                    window.paint_path(path, hsla(*color, scene.opacity));
                }
            }
            Prim::Stroke {
                pts,
                width,
                color,
                closed,
            } => {
                if color[3] <= 0. || pts.len() < 2 {
                    continue;
                }
                let pts: Vec<_> = pts.iter().map(|p| at(*p)).collect();
                let mut path = PathBuilder::stroke(px((width * scene.scale * unit).max(0.5)));
                path.add_polygon(&pts, *closed);
                if let Ok(path) = path.build() {
                    window.paint_path(path, hsla(*color, scene.opacity));
                }
            }
        }
    }
}

/// An element that draws built-in skin `skin` as it looks at clock `t`
/// seconds of the shared preview cycle; fill its parent's size.
pub fn mark(skin: String, t: f32) -> impl IntoElement {
    let mode = preview_mode(t);
    mark_in(skin, mode, t, preview_level(mode, t))
}

/// [`mark`] in an explicit `mode` at `level` (the nav's mark, which follows
/// the live state instead of the preview cycle).
pub fn mark_in(skin: String, mode: Mode, t: f32, level: f32) -> impl IntoElement {
    mark_with(skin, mode, t, level, palette_for(mode))
}

/// [`mark_in`] wearing `pal` (the agent watcher's centre orb).
pub fn mark_with(skin: String, mode: Mode, t: f32, level: f32, pal: Palette) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window: &mut Window, _: &mut App| {
            if let Some(s) = scene_with(&skin, mode, t, level, false, pal) {
                paint(&s, bounds, window);
            }
        },
    )
    .size_full()
}

/// The mode the nav's mark shows (`liveMark.ts::markMode`, with what the
/// desktop knows): paused, speaking, else idle.
pub fn nav_mode(paused: bool, speaking: bool) -> Mode {
    if paused {
        Mode::Paused
    } else if speaking {
        Mode::Speak
    } else {
        Mode::Idle
    }
}

/// The agent watcher centre orb's mode for the server poll's Naru state
/// (`agentOrbit.ts::orbitIndicator` then `liveMark.ts::markMode`): speaking,
/// working or resting, else idle (listening included).
pub fn orbit_mode(state: &str) -> Mode {
    match state {
        "speaking" => Mode::Speak,
        "working" | "resting" => Mode::Think,
        _ => Mode::Idle,
    }
}

/// The centre orb's palette (`agentOrbit.ts::orbitPalettes`): one theme
/// colour per look, every bar and the glow (heard `cyan`, speaking `violet`,
/// thinking `amber`); idle and paused keep the mark's own, not the brand's
/// (`paletteFor(mode)` without `brandIdle`). Colours are 0-255 rgb.
pub fn orbit_palette(mode: Mode, cyan: [f32; 3], violet: [f32; 3], amber: [f32; 3]) -> Palette {
    let one = |c: [f32; 3]| Palette {
        bars: [c; 4],
        glow: c,
    };
    match mode {
        Mode::Hear => one(cyan),
        Mode::Speak => one(violet),
        Mode::Think => one(amber),
        Mode::Idle | Mode::Paused => Palette {
            bars: [0x3b3550, 0x4a4366, 0x5b537c, 0x6d6592].map(hex),
            glow: hex(0x6d6592),
        },
    }
}

/// `markSkinCustom.ts::exportFilename`: `<name>.html`, path-unsafe characters
/// dashed.
pub fn export_filename(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| {
            if "/\\:*?\"<>|".contains(c) || (c as u32) < 0x20 {
                '-'
            } else {
                c
            }
        })
        .collect();
    let safe = safe.trim();
    format!("{}.html", if safe.is_empty() { "mark-skin" } else { safe })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_orbit_mode_follows_the_polled_state() {
        assert_eq!(orbit_mode("speaking"), Mode::Speak);
        assert_eq!(orbit_mode("working"), Mode::Think);
        assert_eq!(orbit_mode("resting"), Mode::Think);
        assert_eq!(orbit_mode("listening"), Mode::Idle);
        assert_eq!(orbit_mode("idle"), Mode::Idle);
    }

    #[test]
    fn the_orbit_palette_is_one_theme_colour_per_look() {
        let (c, v, a) = ([1., 2., 3.], [4., 5., 6.], [7., 8., 9.]);
        assert_eq!(orbit_palette(Mode::Hear, c, v, a).bars, [c; 4]);
        assert_eq!(orbit_palette(Mode::Speak, c, v, a).glow, v);
        assert_eq!(orbit_palette(Mode::Think, c, v, a).bars[0], a);
        let idle = orbit_palette(Mode::Idle, c, v, a);
        assert_eq!(idle, orbit_palette(Mode::Paused, c, v, a));
        assert_eq!(idle.bars[0], [0x3b as f32, 0x35 as f32, 0x50 as f32]);
    }

    #[test]
    fn nav_mode_follows_pause_then_speech() {
        assert_eq!(nav_mode(false, false), Mode::Idle);
        assert_eq!(nav_mode(false, true), Mode::Speak);
        assert_eq!(nav_mode(true, true), Mode::Paused);
        assert_eq!(nav_mode(true, false), Mode::Paused);
    }

    #[test]
    fn the_preview_cycles_through_five_states_two_seconds_each() {
        let names: Vec<_> = [0., 2., 4., 6., 8., 10., -3.]
            .map(|t| preview_mode(t).name())
            .into();
        assert_eq!(
            names,
            [
                "idle", "hearing", "speaking", "thinking", "paused", "idle", "idle"
            ]
        );
        assert_eq!(preview_mode(1.99), Mode::Idle);
        assert_eq!(preview_mode(2.0), Mode::Hear);
    }

    #[test]
    fn the_made_up_mic_level_stays_in_the_web_range() {
        for i in 0..400 {
            let rms = preview_mic_rms(i as f32 * 0.05);
            assert!((0.01..=0.12).contains(&rms), "{rms}");
        }
        assert_eq!(level_from_rms(0.), 0.);
        assert_eq!(level_from_rms(0.004), 0.);
        assert!((level_from_rms(0.0625) - 0.5).abs() < 1e-6);
        assert_eq!(level_from_rms(1.), 1.);
    }

    #[test]
    fn the_levels_follow_the_mode() {
        assert_eq!(preview_level(Mode::Idle, 3.), 0.);
        assert_eq!(preview_level(Mode::Paused, 3.), 0.);
        assert_eq!(preview_level(Mode::Think, 3.), 0.);
        for i in 0..200 {
            let t = i as f32 * 0.07;
            assert!((0.35..=1.0).contains(&preview_level(Mode::Speak, t)));
            assert!((0.0..=1.0).contains(&preview_level(Mode::Hear, t)));
        }
    }

    #[test]
    fn the_previews_wear_the_favicons_idle_colours() {
        let idle = palette_for(Mode::Idle);
        assert_eq!(idle, palette_for(Mode::Paused));
        assert_eq!(idle.bars[0], [138., 43., 255.]);
        assert_eq!(idle.glow, [41., 230., 255.]);
        assert_eq!(palette_for(Mode::Speak).bars[3], [255., 226., 168.]);
    }

    #[test]
    fn the_waveform_rests_flat_and_dims_when_paused() {
        let idle = wave_frame(Mode::Idle, 0., 0., false);
        assert_eq!(idle.bars, [1.; 7]);
        assert_eq!(idle.core, 0.35);
        let paused = wave_frame(Mode::Paused, 5., 0.9, false);
        assert_eq!(paused.opacity, 0.5);
        assert_eq!(paused.bars, [0.6; 7]);
        // Louder means bigger.
        assert!(
            wave_frame(Mode::Hear, 1., 1., false).scale
                > wave_frame(Mode::Hear, 1., 0., false).scale
        );
        // The thinking shimmer stays within 0.55..1.
        for i in 0..7 {
            let s = wave_frame(Mode::Think, 0.8, 0., false).bars[i];
            assert!((0.55..=1.0).contains(&s), "{s}");
        }
    }

    #[test]
    fn reduced_motion_halves_the_clock() {
        assert_eq!(
            wave_frame(Mode::Idle, 4., 0., true),
            wave_frame(Mode::Idle, 2., 0., false)
        );
        assert_eq!(
            face_frame(Mode::Idle, 6., 0., true),
            face_frame(Mode::Idle, 3., 0., false)
        );
    }

    #[test]
    fn the_face_blinks_briefly_and_not_in_between() {
        // The first gap is 3.1 s: the blink is the last 0.12 s of it.
        assert_eq!(blink_lid(0.), 0.);
        assert_eq!(blink_lid(2.9), 0.);
        assert!(blink_lid(3.04) > 0.9);
        assert_eq!(blink_lid(3.2), 0.);
        // The cycle repeats.
        let cycle: f32 = BLINK_GAPS.iter().sum();
        assert!((blink_lid(3.04) - blink_lid(3.04 + cycle)).abs() < 1e-3);
    }

    #[test]
    fn the_face_opens_its_mouth_with_the_voice_and_dims_when_paused() {
        let quiet = face_frame(Mode::Speak, 1., 0., false);
        let loud = face_frame(Mode::Speak, 1., 1., false);
        assert!(loud.mouth_open > quiet.mouth_open);
        assert!(quiet.mouth_open >= 0.12 - 1e-6);
        let paused = face_frame(Mode::Paused, 1., 1., false);
        assert_eq!(
            (paused.opacity, paused.eye_open, paused.mouth_open),
            (0.5, 0.4, 0.)
        );
        let think = face_frame(Mode::Think, 1., 0., false);
        assert_eq!(think.brow_tilt, 12.);
        assert!(think.gaze_y < 0.);
    }

    #[test]
    fn the_blob_outline_is_closed_and_follows_its_radii() {
        let round = [1.; BLOB_POINTS];
        let pts = blob_points(&round, 32., 32., 22., 0.);
        assert_eq!(pts.len(), BLOB_POINTS * 6);
        // The first sample is the first point, at angle 0.
        assert!((pts[0].0 - 54.).abs() < 1e-3 && (pts[0].1 - 32.).abs() < 1e-3);
        // A rounded outline stays near the circle.
        for p in &pts {
            let d = ((p.0 - 32.).powi(2) + (p.1 - 32.).powi(2)).sqrt();
            assert!((d - 22.).abs() < 1.0, "{d}");
        }
        // A bigger radius pushes its point out.
        let mut bump = round;
        bump[0] = 1.3;
        assert!(blob_points(&bump, 32., 32., 22., 0.)[0].0 > 60.);
        let paused = blob_frame(Mode::Paused, 3., 1., false);
        assert_eq!((paused.spin, paused.opacity), (0., 0.5));
    }

    #[test]
    fn every_built_in_skin_draws_in_every_mode_and_others_do_not() {
        for skin in ["waveform", "face", "blob"] {
            assert!(is_builtin(skin));
            for mode in PREVIEW_MODES {
                let s = scene(skin, mode, 1.3, preview_level(mode, 1.3), false).unwrap();
                assert!(!s.prims.is_empty());
                assert!(
                    s.scale > 0.8 && s.scale < 1.3,
                    "{skin} {mode:?} {}",
                    s.scale
                );
                for p in &s.prims {
                    let pts = match p {
                        Prim::Fill { pts, .. } | Prim::Stroke { pts, .. } => pts,
                    };
                    assert!(pts.iter().all(|(x, y)| x.is_finite() && y.is_finite()));
                    assert!(
                        pts.iter()
                            .all(|(x, y)| (-4.0..68.0).contains(x) && (-4.0..68.0).contains(y))
                    );
                }
            }
            assert_eq!(
                scene(skin, Mode::Paused, 0., 0., false).unwrap().opacity,
                0.5
            );
        }
        assert_eq!(
            scene("waveform", Mode::Idle, 0., 0., false)
                .unwrap()
                .prims
                .len(),
            21
        );
        assert!(scene("custom-3", Mode::Idle, 0., 0., false).is_none());
        assert!(!is_builtin("custom-3"));
    }

    #[test]
    fn the_skins_differ_from_each_other() {
        let a = scene("waveform", Mode::Idle, 1., 0., false).unwrap();
        let b = scene("face", Mode::Idle, 1., 0., false).unwrap();
        let c = scene("blob", Mode::Idle, 1., 0., false).unwrap();
        assert!(a != b && b != c && a != c);
    }

    #[test]
    fn an_exported_skin_is_named_after_it() {
        assert_eq!(export_filename("My Skin"), "My Skin.html");
        assert_eq!(
            export_filename("a/b\\c:d*e?f\"g<h>i|j"),
            "a-b-c-d-e-f-g-h-i-j.html"
        );
        assert_eq!(export_filename("  "), "mark-skin.html");
        assert_eq!(export_filename(""), "mark-skin.html");
        assert_eq!(export_filename("tab\there"), "tab-here.html");
    }
}
