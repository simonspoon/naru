//! The Settings screen's Pricing tab: the per-model-family rates the CC
//! Dashboard's estimated cost is computed from, and the CC index reset
//! (`PricingSection`, `PriceRow`, `NewPriceRow`, `ResetCcIndex`).
//!
//! The pure parts are a port of `frontend/src/pricingDraft.ts`: a rate is
//! edited as text (half-typed `0.` has to survive a keystroke), a wholly blank
//! row is "use the built-in rate" (saved as `null`: the reset for a family
//! Naru ships, the delete for a prefix the person added), a blank box in a
//! part-filled row of a built-in family is that family's rate, a new row needs
//! all five numbers. Only the changed rows are sent.
//!
//! Core calls: `config::pricing()` reads the table, `config::save_pricing`
//! writes it (what `update_config_pricing` calls); the reset is
//! `cc::reset_and_sync(store)` on the data thread, the one function `naru cc
//! reset` and `POST /api/cc/reset` share (the API serializes it with its own
//! in-process sync gate; here it runs on its own connection, in the background,
//! and SQLite's busy timeout orders its writes against the data thread's).
//!
//! Context tiers (`TierRows` on the web): a row shows the tiers it has (its
//! own, else the built-in's), each a threshold and five rates, and `add tier` /
//! `remove tier` edit them in place. As on the web a row's tiers are untouched
//! (`Draft::tiers == None`: carried through a save as they are) until they
//! differ from what the row started with, then they are sent as typed, sorted
//! ascending; every box is required, a threshold is a whole number >= 1 and no
//! two share one. Removing the last tier of a built-in family leaves its boxes
//! blank, so it is not an override (the web's `isBlank` counts the same).
//!
//! **Not ported**: nothing of the Pricing tab. A rate is parsed as a decimal
//! (`1.5`, `.5`, `1e3`), so the JavaScript-only `0x10` is refused. Blanking
//! every rate box of a row whose configured value holds tiers is refused
//! (`tier_loss`), as the tiers would silently stay; `reset to default` is the
//! deliberate way to drop them. The Reset CC index button arms first and runs
//! on the second press, as the web's confirm does; the 10-30 s re-read runs in
//! the background on a connection of its own.

use super::{
    Save, button, error_label, heading_h, label, line_input, muted, save_error, save_row, unloaded,
};
use crate::Main;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Subscription, WeakEntity, Window, div, px,
};
use gpui_component::ActiveTheme;
use gpui_component::input::{InputEvent, InputState};
use naru::core::{ConfigPrice, ContextTier, ModelRates, cc, config};
use std::collections::{HashMap, HashSet};

/// The five rate fields, in the order the editor lays them out: `cache_write`
/// is the 5-minute-TTL write, `cache_write_1h` the 1-hour one.
pub const RATE_FIELDS: [&str; 5] = [
    "input",
    "output",
    "cache_read",
    "cache_write",
    "cache_write_1h",
];

/// The column headings, parallel to [`RATE_FIELDS`].
const HEADINGS: [&str; 5] = [
    "input",
    "output",
    "cache read",
    "cache write 5m",
    "cache write 1h",
];

/// One row's five boxes as typed.
pub type Texts = [String; 5];

fn rate_of(r: &ModelRates, i: usize) -> f64 {
    [
        r.input,
        r.output,
        r.cache_read,
        r.cache_write,
        r.cache_write_1h,
    ][i]
}

/// The boxes for a configured value; an unconfigured row is blank.
pub fn texts_of(value: Option<&ModelRates>) -> Texts {
    std::array::from_fn(|i| value.map_or(String::new(), |r| rate_of(r, i).to_string()))
}

/// True when every box is blank, the "no override" state.
pub fn is_blank(texts: &Texts) -> bool {
    texts.iter().all(|t| t.trim().is_empty())
}

/// The complaint about one rate box, or `None`. Blank is only an error when
/// the rest of the row is not blank (see [`row_errors`]).
pub fn rate_error(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Some("required".to_string());
    }
    match trimmed.parse::<f64>() {
        Ok(n) if n.is_finite() => (n < 0.0).then(|| "must be ≥ 0".to_string()),
        _ => Some("not a number".to_string()),
    }
}

/// Mirrors `config::validate_prefix`, so the mistake is named as it is typed.
pub fn prefix_error(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Some("a model prefix is required".to_string());
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Some("a model id has no whitespace".to_string());
    }
    if trimmed.chars().count() > 64 {
        return Some("longer than 64 characters".to_string());
    }
    None
}

/// One context tier's boxes as typed: the token threshold, then the five rates
/// in [`RATE_FIELDS`] order.
pub type TierText = [String; 6];

/// The tier boxes' names: the threshold, then the five rates.
pub const TIER_FIELDS: [&str; 6] = [
    "above_tokens",
    "input",
    "output",
    "cache_read",
    "cache_write",
    "cache_write_1h",
];

/// The boxes for a configured tier.
pub fn tier_text_of(t: &ContextTier) -> TierText {
    [
        t.above_tokens.to_string(),
        t.input.to_string(),
        t.output.to_string(),
        t.cache_read.to_string(),
        t.cache_write.to_string(),
        t.cache_write_1h.to_string(),
    ]
}

/// The boxes for a rate set's tiers, in its order.
pub fn tier_texts_of(value: Option<&ModelRates>) -> Vec<TierText> {
    value.map_or_else(Vec::new, |r| r.tiers.iter().map(tier_text_of).collect())
}

/// One row as drafted: the five boxes, and the context tiers if they were
/// edited. `tiers` has two states, as the web's: `None` = untouched (the tiers
/// the row already has, its own else the built-in's); `Some` = as typed,
/// possibly empty (explicitly flat).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub texts: Texts,
    pub tiers: Option<Vec<TierText>>,
}

impl Draft {
    /// Boxes only, tiers untouched.
    pub fn of(texts: Texts) -> Self {
        Draft { texts, tiers: None }
    }
}

/// True when the boxes are blank and no tier was drafted: the "no override"
/// state (an untouched row is blank whatever tiers it holds).
pub fn is_draft_blank(draft: &Draft) -> bool {
    is_blank(&draft.texts) && draft.tiers.as_ref().is_none_or(|t| t.is_empty())
}

/// The complaints about a row's drafted tiers: every box is required, a
/// threshold is a whole number ≥ 1, and no two tiers share a threshold (the
/// server rejects a duplicate, naming it).
pub fn tier_errors(tiers: Option<&[TierText]>) -> Vec<String> {
    let mut errors = Vec::new();
    let mut seen = HashSet::new();
    for (i, tier) in tiers.unwrap_or_default().iter().enumerate() {
        let n = i + 1;
        let t = tier[0].trim();
        match threshold_of(t) {
            _ if t.is_empty() => errors.push(format!("tier {n} above_tokens: required")),
            None => errors.push(format!("tier {n} above_tokens: must be a whole number ≥ 1")),
            Some(v) if !seen.insert(v) => errors.push(format!(
                "tier {n} above_tokens: {v} is already used by another tier"
            )),
            Some(_) => {}
        }
        for (field, text) in RATE_FIELDS.iter().zip(&tier[1..]) {
            if let Some(e) = rate_error(text) {
                errors.push(format!("tier {n} {field}: {e}"));
            }
        }
    }
    errors
}

/// A threshold box as a whole number ≥ 1 (`100000`, `1e5`), else `None`.
fn threshold_of(text: &str) -> Option<u64> {
    let v: f64 = text.parse().ok()?;
    (v.is_finite() && v.fract() == 0.0 && (1.0..=9_007_199_254_740_991.0).contains(&v))
        .then_some(v as u64)
}

/// Every error in one drafted row: the prefix's, plus each rate's unless the
/// row is entirely blank (the legitimate "remove this override"), plus its
/// tiers'. `defaults` is the built-in rate the boxes show as placeholders: a
/// blank box of a part-filled row means "that rate" and is no error; a prefix
/// the person added has none, so there a blank box is `required`.
pub fn row_errors(prefix: &str, draft: &Draft, defaults: Option<&ModelRates>) -> Vec<String> {
    let mut errors = Vec::new();
    errors.extend(prefix_error(prefix));
    if !is_draft_blank(draft) {
        for (field, text) in RATE_FIELDS.iter().zip(&draft.texts) {
            if defaults.is_some() && text.trim().is_empty() {
                continue;
            }
            if let Some(e) = rate_error(text) {
                errors.push(format!("{field}: {e}"));
            }
        }
    }
    errors.extend(tier_errors(draft.tiers.as_deref()));
    errors
}

/// The rates a part-filled row resolves to: each box as typed, each blank one
/// from the built-in rate. Only meaningful once [`row_errors`] is empty. The
/// context tiers are the drafted ones, ascending (the order the server stores;
/// none left off), else `base`'s (the configured value's, else the built-in's).
pub fn resolve_rates(
    draft: &Draft,
    defaults: Option<&ModelRates>,
    base: Option<&ModelRates>,
) -> ModelRates {
    let at = |i: usize| {
        let text = draft.texts[i].trim();
        match defaults {
            Some(d) if text.is_empty() => rate_of(d, i),
            _ => text.parse().unwrap_or(0.0),
        }
    };
    let tiers = match &draft.tiers {
        None => base.map(|b| b.tiers.clone()).unwrap_or_default(),
        Some(tiers) => {
            let num = |t: &str| t.trim().parse().unwrap_or(0.0);
            let mut out: Vec<ContextTier> = tiers
                .iter()
                .map(|t| ContextTier {
                    above_tokens: threshold_of(t[0].trim()).unwrap_or(0),
                    input: num(&t[1]),
                    output: num(&t[2]),
                    cache_read: num(&t[3]),
                    cache_write: num(&t[4]),
                    cache_write_1h: num(&t[5]),
                })
                .collect();
            out.sort_by_key(|t| t.above_tokens);
            out
        }
    };
    ModelRates {
        input: at(0),
        output: at(1),
        cache_read: at(2),
        cache_write: at(3),
        cache_write_1h: at(4),
        tiers,
    }
}

/// What a row's cost will be computed from: the draft, else the default.
pub fn effective_rates(price: &ConfigPrice, draft: &Draft) -> Option<ModelRates> {
    if is_draft_blank(draft) || !row_errors(&price.prefix, draft, price.default.as_ref()).is_empty()
    {
        return price.default.clone();
    }
    Some(resolve_rates(
        draft,
        price.default.as_ref(),
        price.value.as_ref().or(price.default.as_ref()),
    ))
}

/// True when this row's boxes differ from what was last read.
pub fn is_row_changed(price: &ConfigPrice, draft: &Draft) -> bool {
    if is_draft_blank(draft) {
        return price.value.is_some();
    }
    if !row_errors(&price.prefix, draft, price.default.as_ref()).is_empty() {
        return true;
    }
    let resolved = resolve_rates(
        draft,
        price.default.as_ref(),
        price.value.as_ref().or(price.default.as_ref()),
    );
    price.value.as_ref() != Some(&resolved)
}

/// The subset to save: only the rows whose values changed. A row cleared to
/// blank is `None`, the server's "remove this key". A price with no draft is
/// untouched.
pub fn changed_pricing(
    prices: &[ConfigPrice],
    drafts: &HashMap<String, Draft>,
) -> HashMap<String, Option<ModelRates>> {
    let mut changed = HashMap::new();
    for p in prices {
        let Some(draft) = drafts.get(&p.prefix) else {
            continue;
        };
        if !is_row_changed(p, draft) {
            continue;
        }
        changed.insert(
            p.prefix.clone(),
            if is_draft_blank(draft) {
                None
            } else {
                Some(resolve_rates(
                    draft,
                    p.default.as_ref(),
                    p.value.as_ref().or(p.default.as_ref()),
                ))
            },
        );
    }
    changed
}

/// The refusal of a row whose boxes were all blanked while its configured
/// value holds context tiers that are still shown. The web counts tiers as
/// "not blank", so only its explicit reset drops them; here too, `cleared`
/// being that reset (the row's reset button), or removing the tiers by hand.
pub fn tier_loss(price: &ConfigPrice, draft: &Draft, cleared: bool) -> Option<String> {
    let held = price.value.as_ref().map_or(0, |v| v.tiers.len());
    let n = match &draft.tiers {
        Some(t) => t.len(),
        None => held,
    };
    (is_blank(&draft.texts) && !cleared && held > 0 && n > 0).then(|| {
        format!("it holds {n} context tier(s); blank boxes would keep them, use \"reset to default\" to drop them on purpose")
    })
}

/// True when anything is pending. `cleared` holds the prefixes whose reset
/// button was pressed.
pub fn is_dirty(
    prices: &[ConfigPrice],
    drafts: &HashMap<String, Draft>,
    cleared: &HashSet<String>,
) -> bool {
    prices.iter().any(|p| {
        drafts.get(&p.prefix).is_some_and(|d| {
            is_row_changed(p, d) || tier_loss(p, d, cleared.contains(&p.prefix)).is_some()
        })
    })
}

/// True when nothing drafted would be refused.
pub fn is_savable(
    prices: &[ConfigPrice],
    drafts: &HashMap<String, Draft>,
    cleared: &HashSet<String>,
) -> bool {
    prices.iter().all(|p| {
        drafts.get(&p.prefix).is_none_or(|d| {
            row_errors(&p.prefix, d, p.default.as_ref()).is_empty()
                && tier_loss(p, d, cleared.contains(&p.prefix)).is_none()
        })
    })
}

/// A row being added, whose prefix is still being typed.
#[derive(Clone, Debug, PartialEq)]
pub struct NewRow {
    pub prefix: String,
    pub texts: Texts,
    pub tiers: Vec<TierText>,
}

impl NewRow {
    fn draft(&self) -> Draft {
        Draft {
            texts: self.texts.clone(),
            tiers: Some(self.tiers.clone()),
        }
    }
}

/// True for a new row the person has started filling in (so it must be saved).
pub fn is_new_row_started(row: &NewRow) -> bool {
    !row.prefix.trim().is_empty() || !is_draft_blank(&row.draft())
}

/// Every complaint across the new rows.
pub fn new_row_errors(rows: &[NewRow]) -> Vec<String> {
    rows.iter()
        .filter(|r| is_new_row_started(r))
        .flat_map(|r| {
            let mut e = row_errors(&r.prefix, &r.draft(), None);
            if is_blank(&r.texts) {
                e.push("every rate is required on a new prefix".to_string());
            }
            e
        })
        .collect()
}

/// The new rows as save entries, keyed by their trimmed prefix.
pub fn added_pricing(rows: &[NewRow]) -> HashMap<String, Option<ModelRates>> {
    rows.iter()
        .filter(|r| is_new_row_started(r) && new_row_errors(std::slice::from_ref(r)).is_empty())
        .map(|r| {
            (
                r.prefix.trim().to_string(),
                Some(resolve_rates(&r.draft(), None, None)),
            )
        })
        .collect()
}

/// One context tier's six inputs: the threshold, then the five rates.
struct TierInputs {
    fields: [Entity<InputState>; 6],
    _subs: Vec<Subscription>,
}

struct RowInputs {
    prefix: String,
    fields: [Entity<InputState>; 5],
    /// The tiers shown (the row's own, else the built-in's), edited in place.
    tiers: Vec<TierInputs>,
    _subs: Vec<Subscription>,
}

struct NewInputs {
    /// A number that never repeats, for the accessibility ids.
    n: u64,
    prefix: Entity<InputState>,
    fields: [Entity<InputState>; 5],
    tiers: Vec<TierInputs>,
    _subs: Vec<Subscription>,
}

/// Which row a tier button belongs to.
#[derive(Clone)]
enum TierOf {
    Row(String),
    New(u64),
}

fn tier_text_in(tier: &TierInputs, cx: &App) -> TierText {
    std::array::from_fn(|i| tier.fields[i].read(cx).value().to_string())
}

fn tiers_in(tiers: &[TierInputs], cx: &App) -> Vec<TierText> {
    tiers.iter().map(|t| tier_text_in(t, cx)).collect()
}

/// The CC index reset's state.
#[derive(Default)]
pub struct CcReset {
    armed: bool,
    running: bool,
    /// files scanned, files ingested, sessions, messages added.
    report: Option<Result<[i64; 4], String>>,
}

impl CcReset {
    pub fn running(&self) -> bool {
        self.running
    }
    /// What the last run re-read: files scanned, ingested, sessions, messages.
    pub fn report(&self) -> Option<&Result<[i64; 4], String>> {
        self.report.as_ref()
    }
}

/// The Pricing tab's state.
#[derive(Default)]
pub struct Pricing {
    seq: u64,
    loaded: Option<Result<Vec<ConfigPrice>, String>>,
    rows: Vec<RowInputs>,
    extra: Vec<NewInputs>,
    next_new: u64,
    /// Prefixes whose reset button was pressed and whose boxes are still blank.
    cleared: HashSet<String>,
    status: Save,
    cc: CcReset,
}

fn texts_in(fields: &[Entity<InputState>; 5], cx: &App) -> Texts {
    std::array::from_fn(|i| fields[i].read(cx).value().to_string())
}

impl Pricing {
    pub fn loaded(&self) -> bool {
        matches!(self.loaded, Some(Ok(_)))
    }
    pub fn status(&self) -> &Save {
        &self.status
    }
    pub fn cc(&self) -> &CcReset {
        &self.cc
    }
    /// The rows as last read.
    pub fn prices(&self) -> &[ConfigPrice] {
        match &self.loaded {
            Some(Ok(p)) => p,
            _ => &[],
        }
    }

    /// The rows as typed. A row's tiers are `None` while they still read as the
    /// ones it started with (its own, else the built-in's), as the web's.
    fn drafts(&self, cx: &App) -> HashMap<String, Draft> {
        self.rows
            .iter()
            .map(|r| {
                let started = self
                    .prices()
                    .iter()
                    .find(|p| p.prefix == r.prefix)
                    .map(|p| tier_texts_of(p.value.as_ref().or(p.default.as_ref())))
                    .unwrap_or_default();
                let typed = tiers_in(&r.tiers, cx);
                let draft = Draft {
                    texts: texts_in(&r.fields, cx),
                    tiers: (typed != started).then_some(typed),
                };
                (r.prefix.clone(), draft)
            })
            .collect()
    }

    fn new_rows(&self, cx: &App) -> Vec<NewRow> {
        self.extra
            .iter()
            .map(|r| NewRow {
                prefix: r.prefix.read(cx).value().to_string(),
                texts: texts_in(&r.fields, cx),
                tiers: tiers_in(&r.tiers, cx),
            })
            .collect()
    }

    fn tiers_mut(&mut self, of: &TierOf) -> Option<&mut Vec<TierInputs>> {
        match of {
            TierOf::Row(prefix) => self
                .rows
                .iter_mut()
                .find(|r| &r.prefix == prefix)
                .map(|r| &mut r.tiers),
            TierOf::New(n) => self
                .extra
                .iter_mut()
                .find(|r| r.n == *n)
                .map(|r| &mut r.tiers),
        }
    }

    fn dirty(&self, cx: &App) -> bool {
        match &self.loaded {
            Some(Ok(prices)) => {
                is_dirty(prices, &self.drafts(cx), &self.cleared)
                    || self.new_rows(cx).iter().any(is_new_row_started)
            }
            _ => false,
        }
    }
}

/// One input with its edit subscription.
fn input(
    value: String,
    placeholder: String,
    row: Option<String>,
    window: &mut Window,
    cx: &mut Context<Main>,
) -> (Entity<InputState>, Subscription) {
    let entity = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .default_value(value)
    });
    let sub = cx.subscribe(&entity, move |this, _, e: &InputEvent, cx| {
        if matches!(e, InputEvent::Change) {
            if this.prefs.pricing.status == Save::Saved {
                this.prefs.pricing.status = Save::Idle;
            }
            // Typing in the row ends its reset.
            if let Some(row) = &row {
                this.prefs.pricing.cleared.remove(row);
            }
        }
        cx.notify();
    });
    (entity, sub)
}

/// Five rate inputs seeded from `texts`, placeholders from `defaults`.
fn rate_inputs(
    texts: &Texts,
    defaults: Option<&ModelRates>,
    row: Option<&str>,
    window: &mut Window,
    cx: &mut Context<Main>,
) -> ([Entity<InputState>; 5], Vec<Subscription>) {
    let mut subs = Vec::new();
    let fields = std::array::from_fn(|i| {
        let placeholder = defaults.map_or("0".to_string(), |d| rate_of(d, i).to_string());
        let (e, s) = input(
            texts[i].clone(),
            placeholder,
            row.map(String::from),
            window,
            cx,
        );
        subs.push(s);
        e
    });
    (fields, subs)
}

/// The inputs of the tiers in `texts`; `row` is the prefix whose reset they end.
fn tier_inputs(
    texts: &[TierText],
    row: Option<&str>,
    window: &mut Window,
    cx: &mut Context<Main>,
) -> Vec<TierInputs> {
    texts
        .iter()
        .map(|t| {
            let mut subs = Vec::new();
            let fields = std::array::from_fn(|i| {
                let placeholder = if i == 0 { "100000" } else { "0" };
                let (e, s) = input(
                    t[i].clone(),
                    placeholder.to_string(),
                    row.map(String::from),
                    window,
                    cx,
                );
                subs.push(s);
                e
            });
            TierInputs {
                fields,
                _subs: subs,
            }
        })
        .collect()
}

impl Main {
    pub(crate) fn load_pricing(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.prefs.pricing.seq += 1;
        let seq = self.prefs.pricing.seq;
        let read = self.config_call(|_| config::pricing());
        cx.spawn_in(window, async move |this, cx| {
            let read = read.await;
            this.update_in(cx, |this, window, cx| {
                this.pricing_read(seq, read, None, window, cx)
            })
            .ok();
        })
        .detach();
    }

    fn pricing_read(
        &mut self,
        seq: u64,
        read: Result<Vec<ConfigPrice>, String>,
        // After a save: the rows and new rows as they were when it started. A
        // row is re-seeded only if it still holds that, and only the new rows
        // that were saved (and are unchanged) are dropped.
        snapshot: Option<(HashMap<String, Draft>, Vec<NewRow>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.prefs.pricing.seq != seq {
            return;
        }
        match read {
            Err(e) => match self.prefs.pricing.loaded {
                Some(Ok(_)) => eprintln!("naru-desktop: pricing reload failed: {e}"),
                _ => self.prefs.pricing.loaded = Some(Err(e)),
            },
            Ok(prices) => {
                let clean = !self.prefs.pricing.dirty(cx);
                let current = self.prefs.pricing.drafts(cx);
                let extras = self.prefs.pricing.new_rows(cx);
                let p = &mut self.prefs.pricing;
                // Rows that went away (a prefix the person removed) drop out.
                p.rows
                    .retain(|r| prices.iter().any(|x| x.prefix == r.prefix));
                for price in &prices {
                    let texts = texts_of(price.value.as_ref());
                    match p.rows.iter().find(|r| r.prefix == price.prefix) {
                        None => {
                            let (fields, subs) = rate_inputs(
                                &texts,
                                price.default.as_ref(),
                                Some(&price.prefix),
                                window,
                                cx,
                            );
                            let started =
                                tier_texts_of(price.value.as_ref().or(price.default.as_ref()));
                            let tiers = tier_inputs(&started, Some(&price.prefix), window, cx);
                            p.rows.push(RowInputs {
                                prefix: price.prefix.clone(),
                                fields,
                                tiers,
                                _subs: subs,
                            });
                        }
                        Some(row) => {
                            let reseed = match &snapshot {
                                Some((saved, _)) => {
                                    saved.get(&price.prefix) == current.get(&price.prefix)
                                }
                                None => clean,
                            };
                            if reseed {
                                for (field, text) in row.fields.iter().zip(texts) {
                                    field.update(cx, |i, cx| i.set_value(text, window, cx));
                                }
                                p.cleared.remove(&price.prefix);
                                let started =
                                    tier_texts_of(price.value.as_ref().or(price.default.as_ref()));
                                let tiers = tier_inputs(&started, Some(&price.prefix), window, cx);
                                if let Some(row) =
                                    p.rows.iter_mut().find(|r| r.prefix == price.prefix)
                                {
                                    row.tiers = tiers;
                                }
                            }
                        }
                    }
                }
                // The order of the table, not of arrival.
                p.rows.sort_by_key(|r| {
                    prices
                        .iter()
                        .position(|x| x.prefix == r.prefix)
                        .unwrap_or(usize::MAX)
                });
                if let Some((_, saved_new)) = &snapshot {
                    // What was added (and not touched since) is an ordinary row now.
                    let mut keep = extras
                        .iter()
                        .map(|r| !(is_new_row_started(r) && saved_new.contains(r)));
                    p.extra.retain(|_| keep.next().unwrap_or(true));
                }
                p.loaded = Some(Ok(prices));
            }
        }
        cx.notify();
    }

    fn add_price_row(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let blank: Texts = Default::default();
        let (prefix, mut subs) = {
            let (e, s) = input(
                String::new(),
                "claude-opus-5-mini".to_string(),
                None,
                window,
                cx,
            );
            (e, vec![s])
        };
        let (fields, more) = rate_inputs(&blank, None, None, window, cx);
        subs.extend(more);
        let p = &mut self.prefs.pricing;
        p.next_new += 1;
        p.extra.push(NewInputs {
            n: p.next_new,
            prefix,
            fields,
            tiers: Vec::new(),
            _subs: subs,
        });
        if p.status == Save::Saved {
            p.status = Save::Idle;
        }
        cx.notify();
    }

    fn remove_price_row(&mut self, n: u64, cx: &mut Context<Self>) {
        self.prefs.pricing.extra.retain(|r| r.n != n);
        cx.notify();
    }

    /// Puts the row of `prefix` back to blank (the reset, or the delete for a
    /// prefix the person added); nothing is saved until Save.
    fn clear_price_row(&mut self, prefix: &str, window: &mut Window, cx: &mut Context<Self>) {
        let started = self
            .prefs
            .pricing
            .prices()
            .iter()
            .find(|p| p.prefix == prefix)
            .map(|p| tier_texts_of(p.value.as_ref().or(p.default.as_ref())));
        let Some(started) = started else { return };
        // The tiers go back to what the row would start with, as the web's reset.
        let tiers = tier_inputs(&started, Some(prefix), window, cx);
        if let Some(row) = self
            .prefs
            .pricing
            .rows
            .iter_mut()
            .find(|r| r.prefix == prefix)
        {
            for field in &row.fields {
                field.update(cx, |i, cx| i.set_value("", window, cx));
            }
            row.tiers = tiers;
            self.prefs.pricing.cleared.insert(prefix.to_string());
        }
        cx.notify();
    }

    /// Appends a blank tier to a row (after the ones it shows).
    fn add_tier(&mut self, of: &TierOf, window: &mut Window, cx: &mut Context<Self>) {
        let row = match of {
            TierOf::Row(prefix) => Some(prefix.clone()),
            TierOf::New(_) => None,
        };
        let blank: TierText = Default::default();
        let tier = tier_inputs(std::slice::from_ref(&blank), row.as_deref(), window, cx);
        if let Some(tiers) = self.prefs.pricing.tiers_mut(of) {
            tiers.extend(tier);
        }
        self.tiers_edited(of, cx);
    }

    /// Removes the tier at `index`; removing the last one leaves the row flat.
    fn remove_tier(&mut self, of: &TierOf, index: usize, cx: &mut Context<Self>) {
        if let Some(tiers) = self.prefs.pricing.tiers_mut(of)
            && index < tiers.len()
        {
            tiers.remove(index);
        }
        self.tiers_edited(of, cx);
    }

    /// A tier was added or removed: like typing, it ends the row's reset.
    fn tiers_edited(&mut self, of: &TierOf, cx: &mut Context<Self>) {
        let p = &mut self.prefs.pricing;
        if p.status == Save::Saved {
            p.status = Save::Idle;
        }
        if let TierOf::Row(prefix) = of {
            p.cleared.remove(prefix);
        }
        cx.notify();
    }

    pub(crate) fn save_pricing(&mut self, window: &Window, cx: &mut Context<Self>) {
        let p = &self.prefs.pricing;
        let Some(Ok(prices)) = &p.loaded else {
            return;
        };
        let extra = p.new_rows(cx);
        let drafts = p.drafts(cx);
        if !is_savable(prices, &drafts, &p.cleared) || !new_row_errors(&extra).is_empty() {
            return;
        }
        let snapshot = (drafts.clone(), extra.clone());
        let mut changed = changed_pricing(prices, &drafts);
        changed.extend(added_pricing(&extra));
        if changed.is_empty() || p.status == Save::Saving {
            return;
        }
        self.prefs.pricing.status = Save::Saving;
        self.prefs.pricing.seq += 1;
        let seq = self.prefs.pricing.seq;
        let write = self.config_call(move |_| {
            config::save_pricing(&changed).map_err(save_error)?;
            config::pricing()
        });
        cx.spawn_in(window, async move |this, cx| {
            let written = write.await;
            this.update_in(cx, |this, window, cx| match written {
                Ok(fresh) => {
                    this.prefs.pricing.status = Save::Saved;
                    this.pricing_read(seq, Ok(fresh), Some(snapshot), window, cx);
                }
                Err(e) => {
                    this.prefs.pricing.status = Save::Failed(e);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn arm_cc_reset(&mut self, armed: bool, cx: &mut Context<Self>) {
        if !self.prefs.pricing.cc.running {
            self.prefs.pricing.cc.armed = armed;
            cx.notify();
        }
    }

    /// Purges the stored Claude Code telemetry and re-reads every transcript on
    /// disk: `cc::reset_and_sync`, on the background executor with a store of its
    /// own (`Data::open_store`), so the 10-30 s it takes never holds the data
    /// thread that every board, inbox and Settings read and save goes through.
    fn reset_cc_index(&mut self, window: &Window, cx: &mut Context<Self>) {
        let cc = &mut self.prefs.pricing.cc;
        if cc.running || !cc.armed {
            return;
        }
        cc.armed = false;
        cc.running = true;
        cc.report = None;
        let data = self.data.clone();
        let run = cx.background_spawn(async move {
            let mut store = data.open_store()?;
            cc::reset_and_sync(&mut store).map_err(super::core_err)
        });
        cx.spawn_in(window, async move |this, cx| {
            let report = run.await;
            this.update(cx, |this, cx| {
                let cc = &mut this.prefs.pricing.cc;
                cc.running = false;
                cc.report = Some(report.map(|r| {
                    [
                        r.files_scanned,
                        r.files_ingested,
                        r.sessions,
                        r.messages_added,
                    ]
                }));
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }
}

pub fn render(main: &WeakEntity<Main>, prefs: &super::Prefs, cx: &App) -> AnyElement {
    let p = &prefs.pricing;
    let theme = cx.theme();
    let title = heading_h("Model pricing", cx);
    let prices = match &p.loaded {
        Some(Ok(prices)) => prices,
        other => {
            let error = match other {
                Some(Err(e)) => Some(e.as_str()),
                _ => None,
            };
            return div()
                .flex()
                .flex_col()
                .gap_2()
                .child(title)
                .child(unloaded("prefs-price", error, cx))
                .child(render_cc(main, &p.cc, cx))
                .into_any_element();
        }
    };
    let drafts = p.drafts(cx);
    let extra = p.new_rows(cx);
    let new_errors = new_row_errors(&extra);
    let dirty = is_dirty(prices, &drafts, &p.cleared) || extra.iter().any(is_new_row_started);
    let savable = is_savable(prices, &drafts, &p.cleared) && new_errors.is_empty();
    let cell = |inner: Div| inner.w(px(96.)).flex_none();
    let head = div()
        .flex()
        .gap_1()
        .text_color(theme.muted_foreground)
        .child(div().w(px(150.)).flex_none().child("prefix"))
        .children(HEADINGS.iter().map(|h| cell(div()).child(*h)));
    let rows = prices.iter().filter_map(|price| {
        let row = p.rows.iter().find(|r| r.prefix == price.prefix)?;
        let prefix = &price.prefix;
        let draft = drafts.get(prefix)?;
        let loss = tier_loss(price, draft, p.cleared.contains(prefix));
        let overridden = !is_draft_blank(draft) || loss.is_some();
        let mut errors = row_errors(prefix, draft, price.default.as_ref());
        errors.extend(loss);
        let clear = main.clone();
        let key = prefix.clone();
        Some(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .items_center()
                        .child(div().w(px(150.)).flex_none().child(prefix.clone()))
                        .children(RATE_FIELDS.iter().zip(&row.fields).map(|(field, input)| {
                            cell(div()).child(line_input(
                                &format!("prefs-price-{prefix}-{field}"),
                                &format!("{prefix} {field}"),
                                input,
                            ))
                        }))
                        .child(if overridden {
                            let text = if price.default.is_some() {
                                "reset to default"
                            } else {
                                "remove"
                            };
                            button(format!("prefs-price-{prefix}-clear"), text, false, true, cx)
                                .on_click(move |_, window, cx| {
                                    clear
                                        .update(cx, |m, cx| m.clear_price_row(&key, window, cx))
                                        .ok();
                                })
                                .into_any_element()
                        } else {
                            muted("built-in", cx).into_any_element()
                        }),
                )
                .child(render_tiers(
                    main,
                    &format!("prefs-price-{prefix}"),
                    &format!("{prefix} tier"),
                    TierOf::Row(prefix.clone()),
                    &row.tiers,
                    cx,
                ))
                .when(!errors.is_empty(), |d| {
                    d.child(error_label(
                        &format!("prefs-price-{prefix}-error"),
                        format!("{prefix} — {}", errors.join("; ")),
                        cx,
                    ))
                }),
        )
    });
    let new_rows = p.extra.iter().map(|row| {
        let n = row.n;
        let remove = main.clone();
        let line = div()
            .flex()
            .gap_1()
            .items_center()
            .child(div().w(px(150.)).flex_none().child(line_input(
                &format!("prefs-price-new{n}-prefix"),
                "new model prefix",
                &row.prefix,
            )))
            .children(RATE_FIELDS.iter().zip(&row.fields).map(|(field, input)| {
                cell(div()).child(line_input(
                    &format!("prefs-price-new{n}-{field}"),
                    &format!("new prefix {field}"),
                    input,
                ))
            }))
            .child(
                button(
                    format!("prefs-price-new{n}-remove"),
                    "remove",
                    false,
                    true,
                    cx,
                )
                .on_click(move |_, _, cx| {
                    remove.update(cx, |m, cx| m.remove_price_row(n, cx)).ok();
                }),
            );
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(line)
            .child(render_tiers(
                main,
                &format!("prefs-price-new{n}"),
                "new prefix tier",
                TierOf::New(n),
                &row.tiers,
                cx,
            ))
    });
    let (add, save) = (main.clone(), main.clone());
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(title)
        .child(muted(
            "USD per 1M tokens, used for the CC Dashboard's estimated cost. Models are \
             matched by prefix and the longest matching prefix wins; a prefix you add beats \
             every built-in row, so claude-opus prices every Opus release. Leave a row \
             blank to use the built-in rate shown in the boxes; a model no prefix matches \
             is estimated at $0 and named on the dashboard. A change applies on the next \
             dashboard read, past sessions included, with no restart.",
            cx,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(head)
                .children(rows)
                .children(new_rows),
        )
        .child(
            div()
                .flex()
                .items_start()
                .gap_2()
                .child(
                    button(
                        "prefs-price-add".to_string(),
                        "add model prefix",
                        false,
                        true,
                        cx,
                    )
                    .on_click(move |_, window, cx| {
                        add.update(cx, |m, cx| m.add_price_row(window, cx)).ok();
                    }),
                )
                .child(save_row(
                    "prefs-pricing",
                    "save pricing",
                    dirty && savable,
                    dirty && savable,
                    &p.status,
                    cx,
                    move |window, cx| {
                        save.update(cx, |m, cx| m.save_pricing(window, cx)).ok();
                    },
                )),
        )
        .when(!new_errors.is_empty(), |d| {
            d.child(error_label(
                "prefs-pricing-errors",
                new_errors.join("; "),
                cx,
            ))
        })
        .child(render_cc(main, &p.cc, cx))
        .into_any_element()
}

/// A row's context-size tiers: for each, the prompt-token threshold and the
/// five rates a request over it pays, then `add tier`. `base` is the row's
/// accessibility id prefix; the tier boxes are `<base>-tier<i>-<field>`.
fn render_tiers(
    main: &WeakEntity<Main>,
    base: &str,
    aria: &str,
    of: TierOf,
    tiers: &[TierInputs],
    cx: &App,
) -> Div {
    let theme = cx.theme();
    let add = main.clone();
    let add_of = of.clone();
    let rows = tiers.iter().enumerate().map(|(i, tier)| {
        let remove = main.clone();
        let of = of.clone();
        div()
            .flex()
            .gap_1()
            .items_center()
            .child(
                div()
                    .w(px(150.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_color(theme.muted_foreground)
                    .child("above")
                    .child(div().flex_1().child(line_input(
                        &format!("{base}-tier{i}-above"),
                        "context tier threshold (tokens)",
                        &tier.fields[0],
                    ))),
            )
            .children(
                RATE_FIELDS
                    .iter()
                    .zip(&tier.fields[1..])
                    .map(|(field, input)| {
                        div().w(px(96.)).flex_none().child(line_input(
                            &format!("{base}-tier{i}-{field}"),
                            &format!("{aria} {} {field}", i + 1),
                            input,
                        ))
                    }),
            )
            .child(
                button(
                    format!("{base}-tier{i}-remove"),
                    "remove tier",
                    false,
                    true,
                    cx,
                )
                .on_click(move |_, _, cx| {
                    remove.update(cx, |m, cx| m.remove_tier(&of, i, cx)).ok();
                }),
            )
    });
    div()
        .flex()
        .flex_col()
        .gap_1()
        .when(!tiers.is_empty(), |d| {
            d.child(
                label(
                    &format!("{base}-tiers"),
                    "context tiers: a prompt (input + cache read + cache write tokens) over \
                     the threshold pays that tier's rates"
                        .to_string(),
                )
                .text_color(theme.muted_foreground),
            )
        })
        .children(rows)
        .child(div().flex().child(
            button(format!("{base}-tier-add"), "add tier", false, true, cx).on_click(
                move |_, window, cx| {
                    add.update(cx, |m, cx| m.add_tier(&add_of, window, cx)).ok();
                },
            ),
        ))
}

fn render_cc(main: &WeakEntity<Main>, cc: &CcReset, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let (arm, go, off) = (main.clone(), main.clone(), main.clone());
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .children(if cc.running {
                    vec![
                        label("prefs-cc-running", "re-reading transcripts…".to_string())
                            .text_color(theme.muted_foreground)
                            .into_any_element(),
                    ]
                } else if cc.armed {
                    vec![
                muted(
                    "Deletes the stored Claude Code telemetry and re-reads every transcript \
                     on disk (10-30s). Fixes inflated costs recorded before the dedupe fix. \
                     Sessions whose transcript file no longer exists are lost permanently.",
                    cx,
                )
                .w_full()
                .into_any_element(),
                button("prefs-cc-confirm".to_string(), "Confirm reset", false, true, cx)
                    .on_click(move |_, window, cx| {
                        go.update(cx, |m, cx| m.reset_cc_index(window, cx)).ok();
                    })
                    .into_any_element(),
                button("prefs-cc-cancel".to_string(), "Cancel", false, true, cx)
                    .on_click(move |_, _, cx| {
                        off.update(cx, |m, cx| m.arm_cc_reset(false, cx)).ok();
                    })
                    .into_any_element(),
            ]
                } else {
                    vec![
                        button(
                            "prefs-cc-reset".to_string(),
                            "Reset CC index",
                            false,
                            true,
                            cx,
                        )
                        .on_click(move |_, _, cx| {
                            arm.update(cx, |m, cx| m.arm_cc_reset(true, cx)).ok();
                        })
                        .into_any_element(),
                    ]
                }),
        )
        .children(match &cc.report {
            Some(Ok([scanned, ingested, sessions, messages])) if !cc.running => Some(
                label(
                    "prefs-cc-report",
                    format!(
                        "re-indexed {ingested}/{scanned} transcripts — {sessions} sessions, \
                         {messages} messages"
                    ),
                )
                .text_color(theme.success),
            ),
            Some(Err(e)) if !cc.running => Some(error_label("prefs-cc-error", e.clone(), cx)),
            _ => None,
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rates(v: [f64; 5]) -> ModelRates {
        ModelRates {
            input: v[0],
            output: v[1],
            cache_read: v[2],
            cache_write: v[3],
            cache_write_1h: v[4],
            tiers: Vec::new(),
        }
    }

    fn texts(v: [&str; 5]) -> Texts {
        v.map(String::from)
    }

    fn draft(v: [&str; 5]) -> Draft {
        Draft::of(texts(v))
    }

    /// A built-in family (`default`), optionally configured (`value`).
    fn price(prefix: &str, value: Option<[f64; 5]>, default: Option<[f64; 5]>) -> ConfigPrice {
        ConfigPrice {
            prefix: prefix.to_string(),
            value: value.map(rates),
            default: default.map(rates),
        }
    }

    const D: [f64; 5] = [15.0, 75.0, 1.5, 18.75, 30.0];

    #[test]
    fn a_rate_is_a_finite_number_not_below_zero() {
        assert_eq!(rate_error("1.5"), None);
        assert_eq!(rate_error(" 0 "), None);
        assert_eq!(rate_error(".5"), None);
        assert_eq!(rate_error("1e3"), None);
        assert_eq!(rate_error("").as_deref(), Some("required"));
        assert_eq!(rate_error("  ").as_deref(), Some("required"));
        assert_eq!(rate_error("-1").as_deref(), Some("must be ≥ 0"));
        assert_eq!(rate_error("-").as_deref(), Some("not a number"));
        assert_eq!(rate_error("abc").as_deref(), Some("not a number"));
        assert_eq!(rate_error("inf").as_deref(), Some("not a number"));
        assert_eq!(rate_error("NaN").as_deref(), Some("not a number"));
    }

    #[test]
    fn a_prefix_has_no_whitespace_and_a_bounded_length() {
        assert_eq!(prefix_error("claude-opus-5-mini"), None);
        assert_eq!(prefix_error(" x ").as_deref(), None);
        assert_eq!(
            prefix_error("").as_deref(),
            Some("a model prefix is required")
        );
        assert_eq!(
            prefix_error("a b").as_deref(),
            Some("a model id has no whitespace")
        );
        assert_eq!(prefix_error(&"x".repeat(64)), None);
        assert_eq!(
            prefix_error(&"x".repeat(65)).as_deref(),
            Some("longer than 64 characters")
        );
    }

    #[test]
    fn a_blank_box_of_a_built_in_row_means_its_rate_and_a_new_prefix_needs_all_five() {
        let part = texts(["20", "", "", "", ""]);
        assert!(row_errors("claude-opus", &Draft::of(part.clone()), Some(&rates(D))).is_empty());
        let resolved = resolve_rates(&Draft::of(part.clone()), Some(&rates(D)), Some(&rates(D)));
        assert_eq!(resolved, rates([20.0, 75.0, 1.5, 18.75, 30.0]));
        // No default: each blank box is required.
        assert_eq!(
            row_errors("mine", &Draft::of(part.clone()), None),
            [
                "output: required",
                "cache_read: required",
                "cache_write: required",
                "cache_write_1h: required"
            ]
        );
        // A wholly blank row is the reset, not five mistakes.
        assert!(row_errors("claude-opus", &draft(["", "", "", "", ""]), None).is_empty());
        assert_eq!(
            row_errors(
                "claude-opus",
                &draft(["x", "", "", "", ""]),
                Some(&rates(D))
            ),
            ["input: not a number"]
        );
    }

    #[test]
    fn edited_text_round_trips_through_the_rates() {
        let r = rates([0.3, 1.25, 0.0, 3.0, 4.5]);
        assert_eq!(texts_of(Some(&r)), texts(["0.3", "1.25", "0", "3", "4.5"]));
        assert_eq!(texts_of(None), texts(["", "", "", "", ""]));
        assert_eq!(
            resolve_rates(&Draft::of(texts_of(Some(&r))), None, Some(&r)),
            r
        );
    }

    #[test]
    fn a_row_is_changed_only_when_its_values_differ() {
        let built_in = price("claude-opus", None, Some(D));
        // Untouched: blank over no value.
        assert!(!is_row_changed(&built_in, &draft(["", "", "", "", ""])));
        // Typed an override.
        assert!(is_row_changed(&built_in, &draft(["20", "", "", "", ""])));
        // A configured row seeded with its own value is unchanged...
        let configured = price("claude-opus", Some([20.0, 75.0, 1.5, 18.75, 30.0]), Some(D));
        let seeded = Draft::of(texts_of(configured.value.as_ref()));
        assert!(!is_row_changed(&configured, &seeded));
        // ...and blanking it is a change (the reset).
        assert!(is_row_changed(&configured, &draft(["", "", "", "", ""])));
        // An unparseable box counts as changed: the page must not look clean.
        assert!(is_row_changed(&built_in, &draft(["abc", "", "", "", ""])));
    }

    #[test]
    fn only_changed_rows_are_sent_and_a_blank_one_is_null() {
        let a = price("a", None, Some(D));
        let b = price("b", Some([1.0, 2.0, 3.0, 4.0, 5.0]), Some(D));
        let c = price("mine", Some([1.0, 1.0, 1.0, 1.0, 1.0]), None);
        let prices = [a, b, c];
        let drafts = HashMap::from([
            ("a".to_string(), draft(["20", "", "", "", ""])),
            ("b".to_string(), draft(["", "", "", "", ""])),
            ("mine".to_string(), draft(["1", "1", "1", "1", "1"])),
        ]);
        let changed = changed_pricing(&prices, &drafts);
        assert_eq!(changed.len(), 2);
        assert_eq!(changed["a"], Some(rates([20.0, 75.0, 1.5, 18.75, 30.0])));
        assert_eq!(changed["b"], None);
        let none = HashSet::new();
        assert!(is_dirty(&prices, &drafts, &none));
        assert!(is_savable(&prices, &drafts, &none));
        // A row nobody drafted is untouched.
        assert!(changed_pricing(&prices, &HashMap::new()).is_empty());
        assert!(!is_dirty(&prices, &HashMap::new(), &none));
        // A draft the server would refuse blocks the save.
        let bad = HashMap::from([("a".to_string(), draft(["-1", "", "", "", ""]))]);
        assert!(!is_savable(&prices, &bad, &none));
    }

    #[test]
    fn a_rows_tiers_ride_through_a_rate_edit() {
        // The built-in table's haiku 5.5 is priced by prompt length.
        let (prefix, built_in) = config::default_prices()
            .into_iter()
            .find(|(_, r)| !r.tiers.is_empty())
            .expect("a built-in row with tiers");
        let p = ConfigPrice {
            prefix: prefix.to_string(),
            value: None,
            default: Some(built_in.clone()),
        };
        // Typing over one rate keeps the built-in's tiers.
        let edited = HashMap::from([(prefix.to_string(), draft(["9", "", "", "", ""]))]);
        let sent = changed_pricing(std::slice::from_ref(&p), &edited)[prefix]
            .clone()
            .unwrap();
        assert_eq!(sent.input, 9.0);
        assert_eq!(sent.tiers, built_in.tiers);
        // A configured row keeps its own, and is unchanged when seeded as is.
        let configured = ConfigPrice {
            value: Some(built_in.clone()),
            ..p
        };
        let seeded = Draft::of(texts_of(configured.value.as_ref()));
        assert!(!is_row_changed(&configured, &seeded));
        // Clearing the row drops them: the server's reset.
        let cleared = HashMap::from([(prefix.to_string(), draft(["", "", "", "", ""]))]);
        assert_eq!(
            changed_pricing(std::slice::from_ref(&configured), &cleared)[prefix],
            None
        );
    }

    #[test]
    fn blanking_a_row_that_holds_tiers_is_refused_unless_it_is_the_reset() {
        let (prefix, built_in) = config::default_prices()
            .into_iter()
            .find(|(_, r)| !r.tiers.is_empty())
            .expect("a built-in row with tiers");
        let p = ConfigPrice {
            prefix: prefix.to_string(),
            value: Some(built_in.clone()),
            default: Some(built_in),
        };
        let drafts = HashMap::from([(prefix.to_string(), draft(["", "", "", "", ""]))]);
        let (none, cleared) = (HashSet::new(), HashSet::from([prefix.to_string()]));
        assert!(
            tier_loss(&p, &drafts[prefix], false)
                .unwrap()
                .contains("context tier")
        );
        assert!(is_dirty(std::slice::from_ref(&p), &drafts, &none));
        assert!(!is_savable(std::slice::from_ref(&p), &drafts, &none));
        // The reset button is the deliberate way: it saves the removal.
        assert!(tier_loss(&p, &drafts[prefix], true).is_none());
        assert!(is_savable(std::slice::from_ref(&p), &drafts, &cleared));
        assert_eq!(
            changed_pricing(std::slice::from_ref(&p), &drafts)[prefix],
            None
        );
        // A row without tiers blanks freely.
        let flat = price("flat", Some([1.0; 5]), None);
        assert!(tier_loss(&flat, &draft(["", "", "", "", ""]), false).is_none());
    }

    #[test]
    fn new_rows_need_a_prefix_and_five_rates_and_blank_ones_are_ignored() {
        let blank = NewRow {
            prefix: String::new(),
            texts: texts(["", "", "", "", ""]),
            tiers: Vec::new(),
        };
        let ok = NewRow {
            prefix: " claude-x ".to_string(),
            texts: texts(["1", "2", "3", "4", "5"]),
            tiers: Vec::new(),
        };
        let half = NewRow {
            prefix: "p".to_string(),
            texts: texts(["1", "", "", "", ""]),
            tiers: Vec::new(),
        };
        let nameless = NewRow {
            prefix: "".to_string(),
            texts: texts(["1", "2", "3", "4", "5"]),
            tiers: Vec::new(),
        };
        let only_prefix = NewRow {
            prefix: "q".to_string(),
            texts: texts(["", "", "", "", ""]),
            tiers: Vec::new(),
        };
        assert!(!is_new_row_started(&blank));
        assert!(is_new_row_started(&only_prefix));
        assert!(new_row_errors(&[blank.clone(), ok.clone()]).is_empty());
        assert_eq!(
            new_row_errors(&[half]),
            [
                "output: required",
                "cache_read: required",
                "cache_write: required",
                "cache_write_1h: required"
            ]
        );
        assert_eq!(new_row_errors(&[nameless]), ["a model prefix is required"]);
        assert_eq!(
            new_row_errors(&[only_prefix]),
            ["every rate is required on a new prefix"]
        );
        let added = added_pricing(&[blank, ok]);
        assert_eq!(added.len(), 1);
        assert_eq!(added["claude-x"], Some(rates([1.0, 2.0, 3.0, 4.0, 5.0])));
    }

    #[test]
    fn what_a_row_costs_from_is_the_draft_else_the_default() {
        let p = price("claude-opus", None, Some(D));
        assert_eq!(
            effective_rates(&p, &draft(["", "", "", "", ""])),
            Some(rates(D))
        );
        assert_eq!(
            effective_rates(&p, &draft(["20", "", "", "", ""])),
            Some(rates([20.0, 75.0, 1.5, 18.75, 30.0]))
        );
        // A refused draft falls back to the default.
        assert_eq!(
            effective_rates(&p, &draft(["x", "", "", "", ""])),
            Some(rates(D))
        );
    }

    fn tier(v: [&str; 6]) -> TierText {
        v.map(String::from)
    }

    fn tiered(texts_: [&str; 5], tiers: Option<Vec<TierText>>) -> Draft {
        Draft {
            texts: texts(texts_),
            tiers,
        }
    }

    const BLANK: [&str; 5] = ["", "", "", "", ""];

    #[test]
    fn a_tier_needs_every_box_a_whole_threshold_and_a_threshold_of_its_own() {
        let ok = tier(["100000", "1", "2", "3", "4", "5"]);
        assert!(tier_errors(Some(std::slice::from_ref(&ok))).is_empty());
        assert!(tier_errors(None).is_empty());
        assert!(tier_errors(Some(&[tier(["1e5", "1", "2", "3", "4", "5"])])).is_empty());
        assert_eq!(
            tier_errors(Some(&[tier(["", "1", "", "3", "x", "-1"])])),
            [
                "tier 1 above_tokens: required",
                "tier 1 output: required",
                "tier 1 cache_write: not a number",
                "tier 1 cache_write_1h: must be ≥ 0",
            ]
        );
        for bad in ["0", "-5", "1.5", "abc", "inf"] {
            assert_eq!(
                tier_errors(Some(&[tier([bad, "1", "2", "3", "4", "5"])])),
                ["tier 1 above_tokens: must be a whole number ≥ 1"],
                "{bad}"
            );
        }
        assert_eq!(
            tier_errors(Some(&[
                ok.clone(),
                tier(["200", "1", "1", "1", "1", "1"]),
                ok
            ])),
            ["tier 3 above_tokens: 100000 is already used by another tier"]
        );
        // The row reports them with its own.
        let d = tiered(BLANK, Some(vec![tier(["", "", "", "", "", ""])]));
        assert!(
            row_errors("mine", &d, None)
                .iter()
                .any(|e| e == "tier 1 above_tokens: required")
        );
    }

    #[test]
    fn an_edited_tier_list_is_sent_ascending_and_an_untouched_one_rides_through() {
        let base = ModelRates {
            tiers: vec![ContextTier {
                above_tokens: 100_000,
                input: 0.5,
                output: 2.5,
                cache_read: 0.05,
                cache_write: 0.625,
                cache_write_1h: 1.0,
            }],
            ..rates(D)
        };
        let p = ConfigPrice {
            prefix: "claude-x".to_string(),
            value: None,
            default: Some(base.clone()),
        };
        // Untouched tiers over a blank row: no override at all.
        assert!(!is_row_changed(&p, &draft(BLANK)));
        assert_eq!(
            tier_texts_of(Some(&base)),
            [tier(["100000", "0.5", "2.5", "0.05", "0.625", "1"])]
        );
        // A tier added after the built-in's, out of order, is sorted on save.
        let added = tiered(
            BLANK,
            Some(vec![
                tier(["50000", "1", "2", "3", "4", "5"]),
                tier(["100000", "0.5", "2.5", "0.05", "0.625", "1"]),
            ]),
        );
        assert!(is_row_changed(&p, &added));
        let sent = changed_pricing(
            std::slice::from_ref(&p),
            &HashMap::from([("claude-x".to_string(), added)]),
        )["claude-x"]
            .clone()
            .unwrap();
        assert_eq!(sent.input, 15.0, "blank boxes take the built-in rates");
        assert_eq!(
            sent.tiers
                .iter()
                .map(|t| t.above_tokens)
                .collect::<Vec<_>>(),
            [50_000, 100_000]
        );
        assert_eq!(sent.tiers[1], base.tiers[0]);
    }

    #[test]
    fn removing_every_tier_of_a_configured_row_flattens_it() {
        let mut v = rates([1.0; 5]);
        v.tiers = vec![ContextTier {
            above_tokens: 10,
            input: 1.0,
            output: 1.0,
            cache_read: 1.0,
            cache_write: 1.0,
            cache_write_1h: 1.0,
        }];
        let p = ConfigPrice {
            prefix: "mine".to_string(),
            value: Some(v),
            default: None,
        };
        let flat = tiered(["1", "1", "1", "1", "1"], Some(Vec::new()));
        assert!(is_row_changed(&p, &flat));
        let sent = changed_pricing(
            std::slice::from_ref(&p),
            &HashMap::from([("mine".to_string(), flat)]),
        )["mine"]
            .clone()
            .unwrap();
        assert!(sent.tiers.is_empty());
        // Blank boxes with the tiers removed by hand are the reset, not a loss.
        let blank_flat = tiered(BLANK, Some(Vec::new()));
        assert!(tier_loss(&p, &blank_flat, false).is_none());
        assert!(is_row_changed(&p, &blank_flat));
        // Blank boxes with the tiers still there are refused.
        assert!(tier_loss(&p, &draft(BLANK), false).is_some());
        // A new row's tiers are sent with it.
        let row = NewRow {
            prefix: "fresh".to_string(),
            texts: texts(["1", "2", "3", "4", "5"]),
            tiers: vec![tier(["200", "1", "1", "1", "1", "1"])],
        };
        assert!(new_row_errors(std::slice::from_ref(&row)).is_empty());
        let added = added_pricing(&[row])["fresh"].clone().unwrap();
        assert_eq!(added.tiers.len(), 1);
        assert_eq!(added.tiers[0].above_tokens, 200);
        // A blank tier on an otherwise blank new row still counts as started.
        let started = NewRow {
            prefix: String::new(),
            texts: texts(BLANK),
            tiers: vec![tier(["", "", "", "", "", ""])],
        };
        assert!(is_new_row_started(&started));
    }
}
