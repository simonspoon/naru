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
//! **Not ported**: editing a row's context-size tiers (`TierRows`). A tier a row
//! already has is carried through a save unchanged (a row's own, else the
//! built-in's) and is dropped only by clearing the row; the tab says how many
//! a row holds. A rate is parsed as a decimal (`1.5`, `.5`, `1e3`), so the
//! JavaScript-only `0x10` is refused. The Reset CC index button arms first and
//! runs on the second press, as the web's confirm does; the 10-30 s re-read runs
//! in the background on a connection of its own.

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
use naru::core::{ConfigPrice, ModelRates, cc, config};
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

/// Every error in one drafted row: the prefix's, plus each rate's unless the
/// row is entirely blank (the legitimate "remove this override"). `defaults`
/// is the built-in rate the boxes show as placeholders: a blank box of a
/// part-filled row means "that rate" and is no error; a prefix the person
/// added has none, so there a blank box is `required`.
pub fn row_errors(prefix: &str, texts: &Texts, defaults: Option<&ModelRates>) -> Vec<String> {
    let mut errors = Vec::new();
    errors.extend(prefix_error(prefix));
    if !is_blank(texts) {
        for (field, text) in RATE_FIELDS.iter().zip(texts) {
            if defaults.is_some() && text.trim().is_empty() {
                continue;
            }
            if let Some(e) = rate_error(text) {
                errors.push(format!("{field}: {e}"));
            }
        }
    }
    errors
}

/// The rates a part-filled row resolves to: each box as typed, each blank one
/// from the built-in rate. Only meaningful once [`row_errors`] is empty. The
/// context tiers are `base`'s (the configured value's, else the built-in's):
/// they are not edited here.
pub fn resolve_rates(
    texts: &Texts,
    defaults: Option<&ModelRates>,
    base: Option<&ModelRates>,
) -> ModelRates {
    let at = |i: usize| {
        let text = texts[i].trim();
        match defaults {
            Some(d) if text.is_empty() => rate_of(d, i),
            _ => text.parse().unwrap_or(0.0),
        }
    };
    ModelRates {
        input: at(0),
        output: at(1),
        cache_read: at(2),
        cache_write: at(3),
        cache_write_1h: at(4),
        tiers: base.map(|b| b.tiers.clone()).unwrap_or_default(),
    }
}

/// What a row's cost will be computed from: the draft, else the default.
pub fn effective_rates(price: &ConfigPrice, texts: &Texts) -> Option<ModelRates> {
    if is_blank(texts) || !row_errors(&price.prefix, texts, price.default.as_ref()).is_empty() {
        return price.default.clone();
    }
    Some(resolve_rates(
        texts,
        price.default.as_ref(),
        price.value.as_ref().or(price.default.as_ref()),
    ))
}

/// True when this row's boxes differ from what was last read.
pub fn is_row_changed(price: &ConfigPrice, texts: &Texts) -> bool {
    if is_blank(texts) {
        return price.value.is_some();
    }
    if !row_errors(&price.prefix, texts, price.default.as_ref()).is_empty() {
        return true;
    }
    let resolved = resolve_rates(
        texts,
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
    drafts: &HashMap<String, Texts>,
) -> HashMap<String, Option<ModelRates>> {
    let mut changed = HashMap::new();
    for p in prices {
        let Some(texts) = drafts.get(&p.prefix) else {
            continue;
        };
        if !is_row_changed(p, texts) {
            continue;
        }
        changed.insert(
            p.prefix.clone(),
            if is_blank(texts) {
                None
            } else {
                Some(resolve_rates(
                    texts,
                    p.default.as_ref(),
                    p.value.as_ref().or(p.default.as_ref()),
                ))
            },
        );
    }
    changed
}

/// The refusal of a row whose boxes were all blanked while it holds context
/// tiers. The web counts tiers as "not blank", so only its explicit reset drops
/// them; here too, `cleared` being that reset (the row's reset button).
pub fn tier_loss(price: &ConfigPrice, texts: &Texts, cleared: bool) -> Option<String> {
    let n = price.value.as_ref().map_or(0, |v| v.tiers.len());
    (is_blank(texts) && !cleared && n > 0).then(|| {
        format!("it holds {n} context tier(s); blank boxes would drop them, use \"reset to default\" to do that on purpose")
    })
}

/// True when anything is pending. `cleared` holds the prefixes whose reset
/// button was pressed.
pub fn is_dirty(
    prices: &[ConfigPrice],
    drafts: &HashMap<String, Texts>,
    cleared: &HashSet<String>,
) -> bool {
    prices.iter().any(|p| {
        drafts.get(&p.prefix).is_some_and(|t| {
            is_row_changed(p, t) || tier_loss(p, t, cleared.contains(&p.prefix)).is_some()
        })
    })
}

/// True when nothing drafted would be refused.
pub fn is_savable(
    prices: &[ConfigPrice],
    drafts: &HashMap<String, Texts>,
    cleared: &HashSet<String>,
) -> bool {
    prices.iter().all(|p| {
        drafts.get(&p.prefix).is_none_or(|t| {
            row_errors(&p.prefix, t, p.default.as_ref()).is_empty()
                && tier_loss(p, t, cleared.contains(&p.prefix)).is_none()
        })
    })
}

/// A row being added, whose prefix is still being typed.
#[derive(Clone, Debug, PartialEq)]
pub struct NewRow {
    pub prefix: String,
    pub texts: Texts,
}

/// True for a new row the person has started filling in (so it must be saved).
pub fn is_new_row_started(row: &NewRow) -> bool {
    !row.prefix.trim().is_empty() || !is_blank(&row.texts)
}

/// Every complaint across the new rows.
pub fn new_row_errors(rows: &[NewRow]) -> Vec<String> {
    rows.iter()
        .filter(|r| is_new_row_started(r))
        .flat_map(|r| {
            let mut e = row_errors(&r.prefix, &r.texts, None);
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
                Some(resolve_rates(&r.texts, None, None)),
            )
        })
        .collect()
}

struct RowInputs {
    prefix: String,
    fields: [Entity<InputState>; 5],
    _subs: Vec<Subscription>,
}

struct NewInputs {
    /// A number that never repeats, for the accessibility ids.
    n: u64,
    prefix: Entity<InputState>,
    fields: [Entity<InputState>; 5],
    _subs: Vec<Subscription>,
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

    fn drafts(&self, cx: &App) -> HashMap<String, Texts> {
        self.rows
            .iter()
            .map(|r| (r.prefix.clone(), texts_in(&r.fields, cx)))
            .collect()
    }

    fn new_rows(&self, cx: &App) -> Vec<NewRow> {
        self.extra
            .iter()
            .map(|r| NewRow {
                prefix: r.prefix.read(cx).value().to_string(),
                texts: texts_in(&r.fields, cx),
            })
            .collect()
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
        snapshot: Option<(HashMap<String, Texts>, Vec<NewRow>)>,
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
                            p.rows.push(RowInputs {
                                prefix: price.prefix.clone(),
                                fields,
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
        if let Some(row) = self.prefs.pricing.rows.iter().find(|r| r.prefix == prefix) {
            for field in &row.fields {
                field.update(cx, |i, cx| i.set_value("", window, cx));
            }
            self.prefs.pricing.cleared.insert(prefix.to_string());
        }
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
        let texts = texts_in(&row.fields, cx);
        let loss = tier_loss(price, &texts, p.cleared.contains(prefix));
        let overridden = !is_blank(&texts) || loss.is_some();
        let mut errors = row_errors(prefix, &texts, price.default.as_ref());
        errors.extend(loss);
        let tiers = price
            .value
            .as_ref()
            .or(price.default.as_ref())
            .map_or(0, |r| r.tiers.len());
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
                .when(tiers > 0, |d| {
                    d.child(
                        label(
                            &format!("prefs-price-{prefix}-tiers"),
                            format!("{tiers} context tier(s), kept as they are"),
                        )
                        .text_color(theme.muted_foreground),
                    )
                })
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
        div()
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
            )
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
        assert!(row_errors("claude-opus", &part, Some(&rates(D))).is_empty());
        let resolved = resolve_rates(&part, Some(&rates(D)), Some(&rates(D)));
        assert_eq!(resolved, rates([20.0, 75.0, 1.5, 18.75, 30.0]));
        // No default: each blank box is required.
        assert_eq!(
            row_errors("mine", &part, None),
            [
                "output: required",
                "cache_read: required",
                "cache_write: required",
                "cache_write_1h: required"
            ]
        );
        // A wholly blank row is the reset, not five mistakes.
        assert!(row_errors("claude-opus", &texts(["", "", "", "", ""]), None).is_empty());
        assert_eq!(
            row_errors(
                "claude-opus",
                &texts(["x", "", "", "", ""]),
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
        assert_eq!(resolve_rates(&texts_of(Some(&r)), None, Some(&r)), r);
    }

    #[test]
    fn a_row_is_changed_only_when_its_values_differ() {
        let built_in = price("claude-opus", None, Some(D));
        // Untouched: blank over no value.
        assert!(!is_row_changed(&built_in, &texts(["", "", "", "", ""])));
        // Typed an override.
        assert!(is_row_changed(&built_in, &texts(["20", "", "", "", ""])));
        // A configured row seeded with its own value is unchanged...
        let configured = price("claude-opus", Some([20.0, 75.0, 1.5, 18.75, 30.0]), Some(D));
        let seeded = texts_of(configured.value.as_ref());
        assert!(!is_row_changed(&configured, &seeded));
        // ...and blanking it is a change (the reset).
        assert!(is_row_changed(&configured, &texts(["", "", "", "", ""])));
        // An unparseable box counts as changed: the page must not look clean.
        assert!(is_row_changed(&built_in, &texts(["abc", "", "", "", ""])));
    }

    #[test]
    fn only_changed_rows_are_sent_and_a_blank_one_is_null() {
        let a = price("a", None, Some(D));
        let b = price("b", Some([1.0, 2.0, 3.0, 4.0, 5.0]), Some(D));
        let c = price("mine", Some([1.0, 1.0, 1.0, 1.0, 1.0]), None);
        let prices = [a, b, c];
        let drafts = HashMap::from([
            ("a".to_string(), texts(["20", "", "", "", ""])),
            ("b".to_string(), texts(["", "", "", "", ""])),
            ("mine".to_string(), texts(["1", "1", "1", "1", "1"])),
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
        let bad = HashMap::from([("a".to_string(), texts(["-1", "", "", "", ""]))]);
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
        let edited = HashMap::from([(prefix.to_string(), texts(["9", "", "", "", ""]))]);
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
        let seeded = texts_of(configured.value.as_ref());
        assert!(!is_row_changed(&configured, &seeded));
        // Clearing the row drops them: the server's reset.
        let cleared = HashMap::from([(prefix.to_string(), texts(["", "", "", "", ""]))]);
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
        let drafts = HashMap::from([(prefix.to_string(), texts(["", "", "", "", ""]))]);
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
        assert!(tier_loss(&flat, &texts(["", "", "", "", ""]), false).is_none());
    }

    #[test]
    fn new_rows_need_a_prefix_and_five_rates_and_blank_ones_are_ignored() {
        let blank = NewRow {
            prefix: String::new(),
            texts: texts(["", "", "", "", ""]),
        };
        let ok = NewRow {
            prefix: " claude-x ".to_string(),
            texts: texts(["1", "2", "3", "4", "5"]),
        };
        let half = NewRow {
            prefix: "p".to_string(),
            texts: texts(["1", "", "", "", ""]),
        };
        let nameless = NewRow {
            prefix: "".to_string(),
            texts: texts(["1", "2", "3", "4", "5"]),
        };
        let only_prefix = NewRow {
            prefix: "q".to_string(),
            texts: texts(["", "", "", "", ""]),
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
            effective_rates(&p, &texts(["", "", "", "", ""])),
            Some(rates(D))
        );
        assert_eq!(
            effective_rates(&p, &texts(["20", "", "", "", ""])),
            Some(rates([20.0, 75.0, 1.5, 18.75, 30.0]))
        );
        // A refused draft falls back to the default.
        assert_eq!(
            effective_rates(&p, &texts(["x", "", "", "", ""])),
            Some(rates(D))
        );
    }
}
