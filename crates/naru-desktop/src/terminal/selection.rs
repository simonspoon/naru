//! The Terminal's selection rules (task 2936): where a pointer falls in the
//! grid, which kind of selection a click count starts (xterm.js's: one click
//! a character range, two a word, three a line), and the selected text. The
//! selection itself is alacritty's (`Term::selection`), held in grid points,
//! so it stays on its text as output scrolls it. No GPUI windows here.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionType};
use alacritty_terminal::term::{Term, viewport_to_point};

/// The visible cell under a pointer at `(x, y)` from the grid's top left, in
/// cells of `cell_w` by `cell_h`, clamped into the grid; and which half of
/// the cell it is on. `(row, col, side)`.
pub fn cell_at(
    x: f32,
    y: f32,
    cell_w: f32,
    cell_h: f32,
    cols: usize,
    rows: usize,
) -> (usize, usize, Side) {
    let clamp = |v: f32, n: usize| (v.max(0.0) as usize).min(n.saturating_sub(1));
    let (fx, fy) = (x / cell_w, y / cell_h);
    let col = clamp(fx, cols);
    let side = if x < 0.0 {
        Side::Left
    } else if fx >= cols as f32 || fx - col as f32 >= 0.5 {
        Side::Right
    } else {
        Side::Left
    };
    (clamp(fy, rows), col, side)
}

/// The selection a press with `click_count` starts.
pub fn kind(click_count: usize) -> SelectionType {
    match click_count {
        0 | 1 => SelectionType::Simple,
        2 => SelectionType::Semantic,
        _ => SelectionType::Lines,
    }
}

/// A visible cell as a grid point (history lines are negative).
fn point<T>(term: &Term<T>, row: usize, col: usize) -> Point {
    let row = row.min(term.screen_lines().saturating_sub(1));
    viewport_to_point(
        term.grid().display_offset(),
        Point::new(row, Column(col.min(term.columns().saturating_sub(1)))),
    )
}

/// Starts a selection at a visible cell. A single click is an empty range
/// until it is dragged, so it clears whatever was selected.
pub fn begin<T>(term: &mut Term<T>, ty: SelectionType, row: usize, col: usize, side: Side) {
    let at = point(term, row, col);
    term.selection = Some(Selection::new(ty, at, side));
}

/// Moves the selection's free end to a visible cell (a drag).
pub fn extend<T>(term: &mut Term<T>, row: usize, col: usize, side: Side) {
    let at = point(term, row, col);
    if let Some(selection) = term.selection.as_mut() {
        selection.update(at, side);
    }
}

/// The selected text, or `None` when nothing is selected.
pub fn selected_text<T>(term: &Term<T>) -> Option<String> {
    term.selection_to_string().filter(|s| !s.is_empty())
}
