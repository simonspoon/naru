//! The knowledge base front page's pure logic (task 2995): a port of
//! `frontend/src/kbFront.ts` — the topic bubble map's sizes, colours and
//! layout, the recent-notes list and the lookup hit rate. No gpui, so each is
//! unit-tested with the web's vectors (`kbFront.test.ts`).

use naru::core::kb::ListedNote;
use serde_json::Value;
use std::collections::BTreeMap;

/// How recently a topic's newest note was updated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Freshness {
    Week,
    Month,
    Quarter,
    Older,
}

impl Freshness {
    /// The legend's order.
    pub const ALL: [Freshness; 4] = [
        Freshness::Week,
        Freshness::Month,
        Freshness::Quarter,
        Freshness::Older,
    ];

    /// `FRESHNESS_LABEL`.
    pub fn label(self) -> &'static str {
        match self {
            Freshness::Week => "Updated this week",
            Freshness::Month => "This month",
            Freshness::Quarter => "Last 3 months",
            Freshness::Older => "Older",
        }
    }
}

const DAY: f64 = 86_400.0;

/// A note's `updated` as Unix seconds (0 when it does not parse), as
/// `updatedMs` reads it.
pub fn updated_secs(updated: &str) -> i64 {
    crate::kb::updated_unix(updated).unwrap_or(0)
}

pub fn freshness(newest: i64, now: i64) -> Freshness {
    let days = (now - newest) as f64 / DAY;
    if days <= 7.0 {
        Freshness::Week
    } else if days <= 30.0 {
        Freshness::Month
    } else if days <= 90.0 {
        Freshness::Quarter
    } else {
        Freshness::Older
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TopicStat {
    pub topic: String,
    pub count: usize,
    /// Unix seconds of the topic's most recently updated note.
    pub newest: i64,
    pub freshness: Freshness,
}

/// `localeCompare`'s shape: case-insensitive first, then the raw strings.
pub fn locale_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

/// One entry per topic, biggest first (ties by name).
pub fn topic_stats(notes: &[ListedNote], now: i64) -> Vec<TopicStat> {
    let mut by: BTreeMap<&str, (usize, i64)> = BTreeMap::new();
    for n in notes {
        let s = by.entry(&n.info.topic).or_insert((0, 0));
        s.0 += 1;
        s.1 = s.1.max(updated_secs(&n.info.updated));
    }
    let mut out: Vec<TopicStat> = by
        .into_iter()
        .map(|(topic, (count, newest))| TopicStat {
            topic: topic.to_string(),
            count,
            newest,
            freshness: freshness(newest, now),
        })
        .collect();
    out.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| locale_cmp(&a.topic, &b.topic))
    });
    out
}

/// Notes newest first (ties by path), at most `limit`.
pub fn recent_notes(notes: &[ListedNote], limit: usize) -> Vec<&ListedNote> {
    let mut out: Vec<&ListedNote> = notes.iter().collect();
    out.sort_by(|a, b| {
        updated_secs(&b.info.updated)
            .cmp(&updated_secs(&a.info.updated))
            .then_with(|| locale_cmp(&a.info.path, &b.info.path))
    });
    out.truncate(limit);
    out
}

/// The counts `naru kb usage` prints (the ones the page reads).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub lookups: u64,
    pub useful: u64,
    pub unused: u64,
    pub unchecked: u64,
    pub empty: u64,
    pub failed: u64,
    pub days: u64,
}

impl Usage {
    /// Reads `core::kb_lookup::usage`'s object; a missing count is 0.
    pub fn from_value(v: &Value) -> Usage {
        let n = |k: &str| v[k].as_u64().unwrap_or(0);
        Usage {
            lookups: n("lookups"),
            useful: n("useful"),
            unused: n("unused"),
            unchecked: n("unchecked"),
            empty: n("empty"),
            failed: n("failed"),
            days: n("days"),
        }
    }
}

/// The automatic lookup's hit rate: the share of lookups that found notes
/// and injected them (useful + unused + unchecked). `None` with no lookups.
pub fn hit_rate(u: &Usage) -> (u64, Option<f64>) {
    let hits = u.useful + u.unused + u.unchecked;
    (
        hits,
        (u.lookups > 0).then(|| hits as f64 / u.lookups as f64),
    )
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bubble {
    pub stat: TopicStat,
    pub x: f64,
    pub y: f64,
    pub r: f64,
}

/// Map-unit radius of the biggest bubble; area is proportional to the note
/// count, but no bubble goes below `MIN_R` so a small topic stays clickable.
pub const MAX_R: f64 = 150.0;
pub const MIN_R: f64 = 26.0;
const GAP: f64 = 4.0;

/// The bubble radius for a topic of `count` notes when the biggest has `max`.
pub fn bubble_radius(count: usize, max: usize) -> f64 {
    MIN_R.max(MAX_R * (count as f64 / max.max(1) as f64).sqrt())
}

/// Packs the topics as non-overlapping circles, biggest at the centre and
/// each next one at the first free spot on an outward spiral. Deterministic.
pub fn pack_bubbles(stats: &[TopicStat]) -> Vec<Bubble> {
    let max = stats.iter().map(|s| s.count).max().unwrap_or(0);
    let mut placed: Vec<Bubble> = Vec::new();
    for s in stats {
        let r = bubble_radius(s.count, max);
        let (mut x, mut y) = (0.0, 0.0);
        if !placed.is_empty() {
            // Archimedean spiral; the step is small against MIN_R so no gap a
            // bubble fits in is skipped by much.
            let mut i = 0u32;
            loop {
                let t = f64::from(i) * 0.05;
                let d = 3.0 * t;
                x = d * t.cos();
                y = d * t.sin();
                if placed
                    .iter()
                    .all(|p| (p.x - x).hypot(p.y - y) >= p.r + r + GAP)
                {
                    break;
                }
                i += 1;
            }
        }
        placed.push(Bubble {
            stat: s.clone(),
            x,
            y,
            r,
        });
    }
    placed
}

/// The box that holds every bubble, with `pad` map units around them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

pub fn bubble_bounds(bubbles: &[Bubble], pad: f64) -> Bounds {
    if bubbles.is_empty() {
        return Bounds {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        };
    }
    let fold = |init: f64, f: fn(f64, f64) -> f64, g: fn(&Bubble) -> f64| {
        bubbles.iter().map(g).fold(init, f)
    };
    let min_x = fold(f64::INFINITY, f64::min, |b| b.x - b.r) - pad;
    let max_x = fold(f64::NEG_INFINITY, f64::max, |b| b.x + b.r) + pad;
    let min_y = fold(f64::INFINITY, f64::min, |b| b.y - b.r) - pad;
    let max_y = fold(f64::NEG_INFINITY, f64::max, |b| b.y + b.r) + pad;
    Bounds {
        x: min_x,
        y: min_y,
        w: max_x - min_x,
        h: max_y - min_y,
    }
}

/// The label font size (map units) that fits `topic` and its count inside a
/// bubble of radius `r`, or `None` when it would be too small to read.
pub fn label_size(topic: &str, r: f64) -> Option<f64> {
    // Text is roughly 0.6em wide per character; the label row gets ~1.6r.
    let chars = topic.chars().count().max(4) as f64;
    let size = (r / 2.4).min((1.6 * r) / (0.6 * chars));
    (size >= 9.0).then_some(size)
}

#[cfg(test)]
mod tests {
    use super::*;
    use naru::core::kb::NoteInfo;

    fn at(s: &str) -> i64 {
        crate::cc::parse_iso_unix(s).unwrap()
    }

    fn note(path: &str, updated: &str) -> ListedNote {
        ListedNote {
            info: NoteInfo {
                path: path.into(),
                id: None,
                topic: path.split('/').nth(1).unwrap().into(),
                title: path.into(),
                tags: Vec::new(),
                updated: updated.into(),
                sessions: Vec::new(),
            },
            first_seen: None,
            last_seen: None,
            seen: 0,
        }
    }

    #[test]
    fn counts_topics_biggest_first_with_their_newest_note() {
        let now = at("2026-11-03T12:00:00Z");
        let s = topic_stats(
            &[
                note("topics/a/1.md", "2026-11-01T00:00:00Z"),
                note("topics/b/1.md", "2026-01-01"),
                note("topics/a/2.md", "2026-09-01T00:00:00Z"),
            ],
            now,
        );
        let got: Vec<_> = s
            .iter()
            .map(|t| (t.topic.as_str(), t.count, t.freshness))
            .collect();
        assert_eq!(got, [("a", 2, Freshness::Week), ("b", 1, Freshness::Older)]);
    }

    #[test]
    fn ties_sort_case_insensitively_first() {
        assert_eq!(locale_cmp("apple", "Banana"), std::cmp::Ordering::Less);
        assert_eq!(locale_cmp("a", "A"), std::cmp::Ordering::Greater);
        let notes = [
            note("topics/b/1.md", "2026-01-01"),
            note("topics/B/1.md", "2026-01-01"),
            note("topics/a/1.md", "2026-01-01"),
            note("topics/C/1.md", "2026-01-01"),
        ];
        let s = topic_stats(&notes, at("2026-01-02T00:00:00Z"));
        let names: Vec<_> = s.iter().map(|t| t.topic.as_str()).collect();
        assert_eq!(names, ["a", "B", "b", "C"]);
    }

    #[test]
    fn buckets_freshness_by_age_in_days() {
        let now = at("2026-11-03T12:00:00Z");
        let ago = |d: i64| now - d * 86_400;
        let got: Vec<_> = [1, 20, 60, 200]
            .iter()
            .map(|&d| freshness(ago(d), now))
            .collect();
        assert_eq!(
            got,
            [
                Freshness::Week,
                Freshness::Month,
                Freshness::Quarter,
                Freshness::Older
            ]
        );
    }

    #[test]
    fn lists_recent_notes_newest_first_capped() {
        let notes: Vec<ListedNote> = (0..12)
            .map(|i| {
                note(
                    &format!("topics/a/{i}.md"),
                    &format!("2026-10-{:02}", i + 1),
                )
            })
            .collect();
        let r = recent_notes(&notes, 10);
        assert_eq!(r.len(), 10);
        assert_eq!(r[0].info.path, "topics/a/11.md");
    }

    #[test]
    fn reports_the_lookup_hit_rate_none_with_no_lookups() {
        let u = Usage {
            lookups: 10,
            useful: 2,
            unused: 3,
            unchecked: 1,
            empty: 3,
            failed: 1,
            days: 28,
        };
        assert_eq!(hit_rate(&u), (6, Some(0.6)));
        let none = Usage {
            lookups: 0,
            useful: 0,
            unused: 0,
            unchecked: 0,
            ..u
        };
        assert_eq!(hit_rate(&none).1, None);
        let v = serde_json::json!({"lookups": 4, "useful": 1, "days": 28});
        assert_eq!(
            Usage::from_value(&v),
            Usage {
                lookups: 4,
                useful: 1,
                days: 28,
                ..Usage::default()
            }
        );
    }

    #[test]
    fn packs_bubbles_without_overlap_area_by_count_a_floor_on_small_ones() {
        let counts = [690, 200, 120, 40, 12, 5, 3, 1, 1, 1];
        let stats: Vec<TopicStat> = counts
            .iter()
            .enumerate()
            .map(|(i, &count)| TopicStat {
                topic: format!("t{i}"),
                count,
                newest: 0,
                freshness: Freshness::Older,
            })
            .collect();
        let b = pack_bubbles(&stats);
        assert_eq!(b.len(), counts.len());
        for i in 0..b.len() {
            for j in i + 1..b.len() {
                let d = (b[i].x - b[j].x).hypot(b[i].y - b[j].y);
                assert!(d >= b[i].r + b[j].r - 1e-9, "{i} and {j} overlap");
            }
        }
        assert_eq!(bubble_radius(1, 690), MIN_R);
        let ratio = bubble_radius(690, 690) / bubble_radius(173, 690);
        assert!((ratio - (690.0f64 / 173.0).sqrt()).abs() < 1e-9);
        let bx = bubble_bounds(&b, 8.0);
        for x in &b {
            assert!(x.x - x.r >= bx.x);
            assert!(x.y + x.r <= bx.y + bx.h);
        }
        assert_eq!(bubble_bounds(&[], 8.0).w, 1.0);
    }

    #[test]
    fn drops_a_label_that_would_be_too_small_to_read() {
        assert!(label_size("agents", 150.0).is_some());
        assert!(label_size("a-very-long-topic-name", MIN_R).is_none());
    }
}
