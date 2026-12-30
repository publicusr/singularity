//! The Home view (#8): the shortcuts grid, Shelves of cover-art Cards, and the feed tail as a grid.
//!
//! Home scrolls by lines (rows cut off at the top or bottom are drawn clipped, covers included) and each Shelf sideways
//! by whole Cards.
//! The layout is a pure function of the feed and the Pane size ([`rows`]); the last frame's rows drive the input.

use crate::app::{App, Hit};
use crate::gfx::{self, ImageKey};
use crate::house;
use crate::theme::Theme;
use crate::ui::{text, blank};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use singularity_proto::{HomeFeed, Shelf};
use std::collections::HashMap;

/// A Card by position in the Home feed as drawn: Shelf index, Card index. Good for one frame only: what outlives a
/// new Home feed (a menu, the selection) holds a [`CardId`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CardRef {
    pub shelf: usize,
    pub card: usize,
}

/// A Shelf by identity: its title and kind.
#[derive(Clone, Debug, PartialEq, Eq)]
struct ShelfId {
    title: String,
    kind: String,
}

impl ShelfId {
    fn of(s: &Shelf) -> ShelfId {
        ShelfId { title: s.title.clone(), kind: s.kind.clone() }
    }

    /// Its index in `feed` now.
    fn find(&self, feed: &HomeFeed) -> Option<usize> {
        feed.shelves.iter().position(|s| s.title == self.title && s.kind == self.kind)
    }
}

/// A Card by identity (#23, like D81's rows): its URI, and the Shelf it's on, since one URI can be on two Shelves (a
/// playlist in the shortcuts and in "Made For You").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardId {
    shelf: ShelfId,
    uri: String,
}

impl CardId {
    pub fn of(feed: &HomeFeed, c: CardRef) -> Option<CardId> {
        let s = feed.shelves.get(c.shelf)?;
        Some(CardId { shelf: ShelfId::of(s), uri: s.cards.get(c.card)?.uri.clone() })
    }

    /// Where the Card is in `feed` now: on its own Shelf, else the same URI on another one; None once it's gone.
    pub fn find(&self, feed: &HomeFeed) -> Option<CardRef> {
        self.on_its_shelf(feed).or_else(|| (0..feed.shelves.len()).find_map(|si| on(feed, si, &self.uri)))
    }

    fn on_its_shelf(&self, feed: &HomeFeed) -> Option<CardRef> {
        on(feed, self.shelf.find(feed)?, &self.uri)
    }
}

/// The Card `uri` on Shelf `si`.
fn on(feed: &HomeFeed, si: usize, uri: &str) -> Option<CardRef> {
    feed.shelves[si].cards.iter().position(|k| k.uri == uri).map(|card| CardRef { shelf: si, card })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// one line of the shortcuts grid
    Shortcuts,
    /// a regular Shelf, scrolled sideways
    Shelf,
    /// one line of the feed tail grid
    Feed,
    /// one line of a titled grid (e.g. one type of search results)
    Grid,
    /// a Shelf of a single Card: its cover with the details beside it, so no empty Card slots trail it (D69)
    Spotlight,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub kind: RowKind,
    pub title: Option<String>,
    /// every Card in the row, including those scrolled out of view
    pub cards: Vec<CardRef>,
    /// how many Cards fit side by side
    pub per_view: usize,
    pub height: u16,
}

/// Sizes shared by every row at the current Pane width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub card_w: u16,
    pub cover_h: u16,
    pub tile_cover_w: u16,
}

const CARD_MIN: u16 = 16;
const CARD_MAX: u16 = 24;
const CARD_GAP: u16 = 2;
const TILE_MIN: u16 = 18;
/// covers never shrink below this many rows
const COVER_MIN_H: u16 = 4;
/// from this many columns a Shelf's heading says which of its Cards show
const RANGE_FROM: u16 = 40;
const TILE_H: u16 = 2;
/// a Home under this many rows (under its search bar) is short: its shortcuts' lines get room between them (#55)
const SHORT_H: u16 = 10;

/// The left edge of the `i`-th of `n` things `c` cells wide across `w` cells: the first at the left margin, the last
/// ending at the right one, the cells left over shared between the gaps, so nothing trails a row at any width (D99).
fn spread(i: usize, n: usize, c: u16, w: u16) -> u16 {
    let (i, n) = (i as u32, n.max(2) as u32 - 1);
    ((2 * i * w.saturating_sub(c) as u32 + n) / (2 * n)) as u16
}

/// Lay out the feed for a Pane of `width`×`height` cells; `aspect` is a cell's height / width in pixels (≈2).
pub fn rows(feed: &HomeFeed, width: u16, height: u16, aspect: f64) -> (Vec<Row>, Metrics) {
    let w = width.saturating_sub(2).max(1); // one cell of margin each side
    let across = |n: usize| ((w + CARD_GAP) / n as u16).saturating_sub(CARD_GAP).max(1);
    // (one Card too wide to be as tall is two)
    let mut per_view = (((w + CARD_GAP) / (CARD_MIN + CARD_GAP)) as usize).max(if w > CARD_MAX { 2 } else { 1 });
    let mut card_w = across(per_view).min(CARD_MAX);
    // square covers, as tall as the width allows, but a Shelf takes at most about half the Pane
    let tall = |w: u16| ((w as f64 / aspect).round() as u16).max(1);
    let max_h = (height.saturating_sub(2) / 2).max(COVER_MIN_H);
    let max_w = ((max_h as f64 * aspect).round() as u16).clamp(1, w);
    if tall(card_w) > max_h {
        // smaller covers, as many as fill the width
        per_view = ((w + CARD_GAP).div_ceil(max_w + CARD_GAP) as usize).max(1);
        card_w = across(per_view).min(max_w);
    }
    // a wide Pane with room for more Cards than its longest Shelf has: bigger Cards (up to half as big again), so the
    // Shelves still reach across instead of stopping halfway
    let most = feed.shelves.iter().filter(|s| !matches!(s.kind.as_str(), "shortcuts" | "feed" | "grid")).map(|s| s.cards.len()).max().unwrap_or(0);
    if most > 1 && per_view > most {
        per_view = most;
        card_w = across(most).min(CARD_MAX * 3 / 2).min(max_w);
    }
    let cover_h = tall(card_w);
    let cols = ((w + 1) / (TILE_MIN + 1)).clamp(1, 4) as usize;
    let tile_cover_w = ((TILE_H as f64 * aspect).round() as u16).max(1);
    let m = Metrics { card_w, cover_h, tile_cover_w };
    let card_row_h = cover_h + 2 + 1;
    // a narrow Home (one column of shortcuts) or a short one shows mostly shortcuts, and their covers would sit on top of
    // each other: there a blank row follows every line of the grid (#55). Medium and larger Homes keep it tight. By the
    // Pane's size alone, so the number of shortcuts never flips the look
    let spaced = cols == 1 || height < SHORT_H;

    let mut out = vec![];
    let mut feed_cards = vec![];
    for (si, s) in feed.shelves.iter().enumerate() {
        let refs = (0..s.cards.len()).map(|card| CardRef { shelf: si, card });
        match s.kind.as_str() {
            "shortcuts" => {
                let all: Vec<CardRef> = refs.collect();
                let lines = all.len().div_ceil(cols);
                for (i, chunk) in all.chunks(cols).enumerate() {
                    // the grid's lines sit tight; a blank row only after the last one. A short last line's tiles share
                    // the whole width (D68): `per_view` is the line's own count
                    let height = TILE_H + u16::from(spaced || i + 1 == lines);
                    out.push(Row { kind: RowKind::Shortcuts, title: None, cards: chunk.to_vec(), per_view: chunk.len(), height });
                }
            }
            "feed" => feed_cards.extend(refs),
            "grid" => {
                let all: Vec<CardRef> = refs.collect();
                for (i, chunk) in all.chunks(per_view).enumerate() {
                    let title = (i == 0).then(|| s.title.clone());
                    let height = card_row_h + u16::from(title.is_some());
                    out.push(Row { kind: RowKind::Grid, title, cards: chunk.to_vec(), per_view, height });
                }
            }
            _ if s.cards.len() == 1 => out.push(Row { kind: RowKind::Spotlight, title: Some(s.title.clone()), cards: refs.collect(), per_view: 1, height: 1 + card_row_h }),
            _ => out.push(Row { kind: RowKind::Shelf, title: Some(s.title.clone()), cards: refs.collect(), per_view, height: 1 + card_row_h }),
        }
    }
    for (i, chunk) in feed_cards.chunks(per_view).enumerate() {
        let title = (i == 0).then(|| "More for you".to_string());
        let height = card_row_h + u16::from(title.is_some());
        out.push(Row { kind: RowKind::Feed, title, cards: chunk.to_vec(), per_view, height });
    }
    (out, m)
}

/// Scroll and selection state, plus the last frame's layout for input.
#[derive(Default)]
pub struct HomeView {
    /// lines scrolled off the top
    pub offset: u16,
    /// the Pane's height last frame
    pub height: u16,
    /// first visible Card of each scrolled Shelf
    pub scroll: HashMap<usize, usize>,
    pub sel: Option<CardRef>,
    pub rows: Vec<Row>,
    /// rows at least partly in view last frame
    pub visible: usize,
    /// Home's search bar sits above the rows (D70): ↑ from the top row reaches it
    pub has_bar: bool,
    /// the search bar holds the selection (`sel` is then None)
    pub on_bar: bool,
}

impl HomeView {
    /// A new Home feed replaces `old` (#23): the selection stays on its Card while that is still on its Shelf (else on
    /// the Card that took its place), and each Shelf keeps its sideways scroll.
    pub fn refeed(&mut self, old: &HomeFeed, new: &HomeFeed) {
        if let Some(s) = self.sel {
            let moved = CardId::of(old, s).and_then(|id| id.on_its_shelf(new));
            let in_place = new.shelves.get(s.shelf).is_some_and(|sh| s.card < sh.cards.len()).then_some(s);
            self.sel = moved.or(in_place);
        }
        self.scroll = std::mem::take(&mut self.scroll)
            .into_iter()
            .filter_map(|(i, first)| Some((ShelfId::of(old.shelves.get(i)?).find(new)?, first)))
            .collect();
    }

    fn first(&self, shelf: usize) -> usize {
        self.scroll.get(&shelf).copied().unwrap_or(0)
    }

    /// Where the selection sits: (row, column within the row's Cards).
    fn sel_pos(&self) -> Option<(usize, usize)> {
        let s = self.sel?;
        self.rows.iter().enumerate().find_map(|(r, row)| row.cards.iter().position(|c| *c == s).map(|c| (r, c)))
    }

    /// Where row `i` starts, in lines from the top of the content.
    fn row_y(&self, i: usize) -> u16 {
        self.rows.iter().take(i).map(|r| r.height).sum()
    }

    fn max_offset(&self) -> u16 {
        self.row_y(self.rows.len()).saturating_sub(self.height.max(1))
    }

    pub fn scroll_lines(&mut self, delta: i32) {
        self.offset = (self.offset as i32 + delta).clamp(0, self.max_offset() as i32) as u16;
    }

    /// A Shelf scrolled sideways never goes past its last Cards: a wider Pane shows more of them, a new feed can have
    /// fewer.
    fn stop_shelves(&mut self) {
        for r in self.rows.iter().filter(|r| r.kind == RowKind::Shelf) {
            if let Some(first) = self.scroll.get_mut(&r.cards[0].shelf) {
                *first = (*first).min(r.cards.len().saturating_sub(r.per_view));
            }
        }
    }

    pub fn scroll_shelf(&mut self, row: usize, delta: i32) {
        let Some(r) = self.rows.get(row) else { return };
        if r.kind != RowKind::Shelf {
            return;
        }
        let shelf = r.cards[0].shelf;
        let max = r.cards.len().saturating_sub(r.per_view);
        let v = (self.first(shelf) as i32 + delta).clamp(0, max as i32) as usize;
        self.scroll.insert(shelf, v);
    }

    /// Arrow-key movement: `dx` within a row, `dy` between rows (keeping the visible column).
    pub fn move_sel(&mut self, dx: i32, dy: i32) {
        if self.rows.is_empty() {
            return;
        }
        if self.on_bar {
            if dy > 0 {
                self.on_bar = false;
                self.offset = 0;
                self.sel = Some(self.rows[0].cards[0]);
            }
            return;
        }
        let Some((r, c)) = self.sel_pos() else {
            // the first row that starts in view
            let first = (0..self.rows.len()).find(|&i| self.row_y(i) >= self.offset).unwrap_or(self.rows.len() - 1);
            self.sel = Some(self.rows[first].cards[0]);
            return;
        };
        let (mut r, mut c) = (r as i32, c as i32);
        if dy < 0 && r == 0 && self.has_bar {
            self.sel = None;
            self.on_bar = true;
            self.offset = 0;
            return;
        }
        if dy != 0 {
            // keep the same on-screen column across rows
            let col = c - self.row_first(r as usize) as i32;
            r = (r + dy).clamp(0, self.rows.len() as i32 - 1);
            c = self.row_first(r as usize) as i32 + col;
        }
        c = (c + dx).clamp(0, self.rows[r as usize].cards.len() as i32 - 1);
        self.sel = Some(self.rows[r as usize].cards[c as usize]);
        self.reveal();
    }

    /// The highlight comes into the Shelves from the songs above them (a short search Pane, D93): the view goes back
    /// to their top, and the top row's first Card on show lights.
    pub fn enter_from_above(&mut self) {
        let Some(row) = self.rows.first() else { return };
        self.offset = 0;
        self.on_bar = false;
        let c = self.row_first(0).min(row.cards.len() - 1);
        self.sel = Some(self.rows[0].cards[c]);
    }

    /// The wheel scrolled the view (D93): a highlighted Card that left it goes to the nearest Card still in view, in
    /// the same on-screen column, so keys never act on a Card that can't be seen. A row counts as in view when its
    /// Cards are whole on screen; with none whole, when they show at all.
    pub fn keep_in_view(&mut self) {
        let Some((r, c)) = self.sel_pos() else { return };
        let (lo, hi) = (self.offset, self.offset + self.height.max(1));
        let whole = |i: usize| self.row_y(i) >= lo && self.row_y(i) + self.content(i) <= hi;
        let some = |i: usize| self.row_y(i) < hi && self.row_y(i) + self.content(i) > lo;
        let pick = |shown: &dyn Fn(usize) -> bool| (0..self.rows.len()).filter(|&i| shown(i)).min_by_key(|&i| i.abs_diff(r));
        let Some(to) = pick(&whole).or_else(|| pick(&some)) else { return };
        let col = c.saturating_sub(self.row_first(r));
        let (first, row) = (self.row_first(to), &self.rows[to]);
        let shown = if row.kind == RowKind::Shelf { row.per_view } else { row.cards.len() };
        let c = if to == r { c.clamp(first, first + shown - 1) } else { first + col.min(shown - 1) };
        self.sel = Some(row.cards[c.min(row.cards.len() - 1)]);
    }

    /// Row `i`'s Cards, in lines (its trailing gap may hang off the view).
    fn content(&self, i: usize) -> u16 {
        let row = &self.rows[i];
        if row.kind == RowKind::Shortcuts { TILE_H } else { row.height.saturating_sub(1) }
    }

    /// Whether the selection is on the top row.
    pub fn on_top_row(&self) -> bool {
        self.sel_pos().is_some_and(|(r, _)| r == 0)
    }

    fn row_first(&self, row: usize) -> usize {
        match self.rows.get(row) {
            Some(r) if r.kind == RowKind::Shelf => self.first(r.cards[0].shelf),
            _ => 0,
        }
    }

    /// Scroll so the selected Card is in view.
    pub fn reveal(&mut self) {
        let Some((r, c)) = self.sel_pos() else { return };
        // the whole row in view (its trailing gap may hang off)
        let (top, content) = (self.row_y(r), self.content(r));
        let height = self.height.max(1);
        if top < self.offset {
            self.offset = top;
        } else if top + content > self.offset + height {
            self.offset = (top + content).saturating_sub(height).min(top);
        }
        self.on_bar = false;
        let row = &self.rows[r];
        if row.kind == RowKind::Shelf {
            let shelf = row.cards[0].shelf;
            let first = self.first(shelf);
            if c < first {
                self.scroll.insert(shelf, c);
            } else if c >= first + row.per_view {
                self.scroll.insert(shelf, c + 1 - row.per_view);
            }
        }
    }
}

/// Home's own feed.
pub fn draw(buf: &mut Buffer, r: Rect, app: &mut App, th: &Theme) {
    let Some(feed) = app.home.take() else { return };
    let view = std::mem::take(&mut app.home_view);
    let (feed, view) = draw_feed(buf, r, app, th, feed, view);
    app.home = Some(feed);
    app.home_view = view;
}

/// Shelves of Cards (Home, or an artist page's releases): drawn with `view`'s scroll and selection; both handed back.
pub fn draw_feed(buf: &mut Buffer, r: Rect, app: &mut App, th: &Theme, feed: HomeFeed, mut view: HomeView) -> (HomeFeed, HomeView) {
    let aspect = app.cell_px.map(|(w, h)| h / w).unwrap_or(2.0);
    let (rows, m) = rows(&feed, r.width, r.height, aspect);
    view.rows = rows;
    view.stop_shelves();
    let focused = app.is_focused(crate::layout::Widget::Home);
    view.height = r.height;
    view.offset = view.offset.min(view.max_offset());
    let (x0, w) = house::sides(r);
    let (top, bottom) = (r.y as i32, r.bottom() as i32);
    let on = |y: i32| y >= top && y < bottom;
    // a rect from line `y` down `h` lines, cut to the Pane
    let clip = |x: u16, y: i32, w: u16, h: u16| {
        let (y0, y1) = (y.max(top), (y + h as i32).min(bottom));
        (y1 > y0).then(|| Rect::new(x, y0 as u16, w, (y1 - y0) as u16))
    };
    let mut y = top - view.offset as i32;
    let mut shown = 0;
    for ri in 0..view.rows.len() {
        let row = view.rows[ri].clone();
        let (ry, h) = (y, row.height as i32);
        y += h;
        if ry + h <= top {
            continue;
        }
        if ry >= bottom {
            break;
        }
        shown += 1;
        let mut cy = ry;
        if let Some(t) = &row.title {
            if on(cy) {
                let ty = cy as u16;
                if row.kind != RowKind::Shelf || row.cards.len() <= row.per_view || w < 8 {
                    house::heading(buf, x0, ty, w, t, "", th);
                } else {
                    // which of its Cards show, and the arrows that move them
                    let first = view.first(row.cards[0].shelf);
                    let range = if w >= RANGE_FROM { format!("{}–{} of {}", first + 1, first + row.per_view, row.cards.len()) } else { String::new() };
                    house::heading(buf, x0, ty, w - if range.is_empty() { 4 } else { 5 }, t, &range, th);
                    let (lx, rx) = (x0 + w - 3, x0 + w - 1);
                    let can_l = first > 0;
                    let can_r = first + row.per_view < row.cards.len();
                    text(buf, lx, ty, 1, "‹", th.s(if can_l { th.fg } else { th.border }));
                    text(buf, rx, ty, 1, "›", th.s(if can_r { th.fg } else { th.border }));
                    app.hit(Rect::new(lx - 2, ty, 3, 1), Hit::ShelfScroll(ri, -1));
                    app.hit(Rect::new(rx - 1, ty, 3, 1), Hit::ShelfScroll(ri, 1));
                }
            }
            cy += 1;
        }
        let first = view.row_first(ri);
        for (i, cref) in row.cards.iter().skip(first).take(row.per_view).enumerate() {
            let card = &feed.shelves[cref.shelf].cards[cref.card];
            let selected = focused && view.sel == Some(*cref);
            let name_st = if selected { th.s(th.accent).add_modifier(Modifier::BOLD) } else { th.s(th.fg).add_modifier(Modifier::BOLD) };
            // the feed tail's Cards are labelled with their section ("Because you liked …")
            let sub = match row.kind {
                RowKind::Feed if !feed.shelves[cref.shelf].title.is_empty() => feed.shelves[cref.shelf].title.as_str(),
                _ => card.subtitle.as_str(),
            };
            let glyph = if card.kind == "artist" { "◍" } else { "♪" };
            let url = card.image_url.clone().unwrap_or_default();
            if row.kind == RowKind::Shortcuts {
                // a short last line stretches its tiles across the Pane
                let tile_w = (w + 1) / row.per_view.max(1) as u16 - 1;
                let x = x0 + spread(i, row.per_view, tile_w, w);
                let cw = m.tile_cover_w.min(tile_w);
                let tw = tile_w.saturating_sub(cw + 1);
                let bg = if selected { th.selection.color() } else { th.bg.color() };
                for (dy, line, st) in [(0, house::clip(&card.name, tw), name_st), (1, house::clip(sub, tw), th.s(th.dim))] {
                    if on(cy + dy) {
                        let ly = (cy + dy) as u16;
                        if selected {
                            blank(buf, x + cw, ly, tw + 1, th.base().bg(bg));
                        }
                        text(buf, x + cw + 1, ly, tw, &line, st.bg(bg));
                    }
                }
                cover_at(buf, x, cy, cw, TILE_H, r, &url, glyph, app, th);
                if let Some(hr) = clip(x, cy, tile_w, TILE_H) {
                    app.hit(hr, Hit::Card(*cref));
                }
            } else if row.kind == RowKind::Spotlight {
                // the cover at Card size, the details beside it
                cover_at(buf, x0, cy, m.card_w, m.cover_h, r, &url, glyph, app, th);
                let tx = x0 + m.card_w + 2;
                let tw = r.right().saturating_sub(tx + 1);
                let kind = match card.kind.as_str() {
                    "show" => "Podcast".to_string(),
                    k => k.chars().take(1).flat_map(char::to_uppercase).chain(k.chars().skip(1)).collect(),
                };
                let mark = if selected { "▸ " } else { "" };
                let name = format!("{mark}{}", card.name);
                let lines = [
                    (house::clip(&name, tw), name_st),
                    (house::clip(&card.subtitle, tw), th.s(th.dim)),
                    (house::clip(&kind, tw), th.s(th.dim)),
                    ("".into(), th.s(th.dim)),
                    (house::clip(if card.kind == "track" { "Enter plays" } else { "Enter opens" }, tw), th.s(th.dim)),
                ];
                // centred on the cover when it is taller than the details
                let top = cy + (m.cover_h.saturating_sub(lines.len() as u16) / 2) as i32;
                for (dy, (line, st)) in lines.iter().enumerate() {
                    let ly = top + dy as i32;
                    if tw > 0 && on(ly) && ly < cy + m.cover_h.max(lines.len() as u16) as i32 {
                        text(buf, tx, ly as u16, tw, line, *st);
                    }
                }
                if let Some(hr) = clip(x0, cy, w, m.cover_h.max(2)) {
                    app.hit(hr, Hit::Card(*cref));
                }
            } else {
                let x = x0 + spread(i, row.per_view, m.card_w, w);
                cover_at(buf, x, cy, m.card_w, m.cover_h, r, &url, glyph, app, th);
                let ty = cy + m.cover_h as i32;
                let mark = if selected { "▸ " } else { "" };
                if on(ty) {
                    text(buf, x, ty as u16, m.card_w, &house::clip(&format!("{mark}{}", card.name), m.card_w), name_st);
                }
                if on(ty + 1) {
                    text(buf, x, ty as u16 + 1, m.card_w, &house::clip(sub, m.card_w), th.s(th.dim));
                }
                if let Some(hr) = clip(x, cy, m.card_w, m.cover_h + 2) {
                    app.hit(hr, Hit::Card(*cref));
                }
            }
        }
    }
    view.visible = shown.max(1);
    // more above / below
    if view.offset > 0 {
        text(buf, r.right().saturating_sub(1), r.y, 1, "▴", th.s(th.dim));
    }
    if view.offset < view.max_offset() {
        text(buf, r.right().saturating_sub(1), r.bottom().saturating_sub(1), 1, "▾", th.s(th.dim));
    }
    (feed, view)
}

/// A cover in the best tier available: kitty pixels, else half-blocks; a quiet placeholder (`glyph`) while it loads.
pub fn cover(buf: &mut Buffer, r: Rect, url: &str, glyph: &str, app: &mut App, th: &Theme) {
    cover_at(buf, r.x, r.y as i32, r.width, r.height, r, url, glyph, app, th);
}

/// `cover` for a `w`×`h` cover whose top line is `y` (maybe outside the Pane), drawn only where it's inside `pane`.
#[allow(clippy::too_many_arguments)]
pub fn cover_at(buf: &mut Buffer, x: u16, y: i32, w: u16, h: u16, pane: Rect, url: &str, glyph: &str, app: &mut App, th: &Theme) {
    let (y0, y1) = (y.max(pane.y as i32), (y + h as i32).min(pane.bottom() as i32));
    if y1 <= y0 || w == 0 {
        return;
    }
    let r = Rect::new(x, y0 as u16, w, (y1 - y0) as u16);
    // cover lines scrolled off the top
    let skip = (y0 - y) as u16;
    let tint = app.art_tint.clone();
    if let Some((cw, ch)) = app.pixel_tier_for(r) {
        if let Some(src) = app.covers.get(url) {
            let (pw, ph) = ((w as f64 * cw).round() as u32, (h as f64 * ch).round() as u32);
            let key = ImageKey { source: crate::covers::tinted_key(url, tint.as_ref()), w: pw, h: ph };
            // only the part in view: the same upload serves every scroll position
            let crop = (r.height < h).then(|| {
                let top = (skip as f64 * ch).round() as u32;
                [0, top, pw, ((r.height as f64 * ch).round() as u32).min(ph - top)]
            });
            if let Some(k) = app.kitty.as_mut() {
                k.place_cropped(key, r, crop, || crate::covers::fit_tinted(&src, pw, ph, tint.as_ref()));
            }
            // blank cells under the image (it sits below text, so nothing may be drawn here)
            app.under_image(buf, r, th);
            return;
        }
    } else if let Some(img) = app.covers.scaled(url, w as u32, h as u32 * 2, tint.as_ref()) {
        gfx::blit_halfblocks_from(&img, buf, r, skip);
        return;
    }
    for yy in r.top()..r.bottom() {
        blank(buf, r.x, yy, r.width, th.base().bg(th.selection.color()));
    }
    text(buf, r.x + r.width / 2, r.y + r.height / 2, 1, glyph, th.s(th.border).bg(th.selection.color()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use singularity_proto::Card;

    fn feed() -> HomeFeed {
        let card = |n: usize| Card { uri: format!("spotify:playlist:{n}"), name: format!("Mix {n}"), subtitle: String::new(), image_url: None, kind: "playlist".into() };
        let shelf = |kind: &str, n: usize| Shelf { id: String::new(), title: kind.into(), kind: kind.into(), cards: (0..n).map(card).collect() };
        HomeFeed { fetched_unix_ms: 0, shelves: vec![shelf("shortcuts", 8), shelf("shelf", 10), shelf("shelf", 3), shelf("feed", 1), shelf("feed", 1), shelf("feed", 1)] }
    }

    #[test]
    fn no_empty_slots_a_short_shortcuts_line_stretches_and_a_lone_card_is_a_spotlight() {
        // (D68, D69) 10 shortcuts in a Pane with room for 3 a line, and a one-Card Shelf ("New release from …")
        let mut f = feed();
        f.shelves[0].cards.extend(feed().shelves[0].cards.iter().take(2).cloned());
        f.shelves.insert(1, Shelf { id: String::new(), title: "New release".into(), kind: "shelf".into(), cards: feed().shelves[0].cards[..1].to_vec() });
        let (rows, _) = rows(&f, 64, 30, 2.0);
        let short: Vec<usize> = rows.iter().filter(|r| r.kind == RowKind::Shortcuts).map(|r| r.per_view).collect();
        assert_eq!(short, [3, 3, 3, 1], "the last line's one tile takes the whole width");
        assert!(rows.iter().filter(|r| r.kind == RowKind::Shortcuts).all(|r| r.cards.len() == r.per_view));
        let spot = rows.iter().find(|r| r.kind == RowKind::Spotlight).expect("a spotlight");
        assert_eq!((spot.cards.len(), spot.title.as_deref()), (1, Some("New release")));
        assert!(rows.iter().filter(|r| r.kind == RowKind::Shelf).all(|r| r.cards.len() > 1));
    }

    #[test]
    fn up_from_the_top_row_reaches_the_search_bar_and_down_leaves_it() {
        let (rows, _) = rows(&feed(), 110, 40, 2.0);
        let mut v = HomeView { rows, height: 40, has_bar: true, ..Default::default() };
        v.move_sel(0, 0);
        assert_eq!(v.sel, Some(CardRef { shelf: 0, card: 0 }));
        v.move_sel(1, 0);
        v.move_sel(0, -1);
        assert!(v.on_bar && v.sel.is_none());
        v.move_sel(0, -1);
        assert!(v.on_bar, "nothing above the bar");
        v.move_sel(0, 1);
        assert!(!v.on_bar);
        assert_eq!(v.sel, Some(CardRef { shelf: 0, card: 0 }));
        // without a bar (an artist page's Shelves) ↑ stays on the top row
        v.has_bar = false;
        v.move_sel(0, -1);
        assert!(!v.on_bar && v.sel.is_some());
    }

    #[test]
    fn rows_follow_the_shelf_structure() {
        let (rows, m) = rows(&feed(), 110, 40, 2.0);
        let kinds: Vec<RowKind> = rows.iter().map(|r| r.kind).collect();
        assert_eq!(kinds, [RowKind::Shortcuts, RowKind::Shortcuts, RowKind::Shelf, RowKind::Shelf, RowKind::Feed]);
        assert_eq!(rows[0].cards.len(), 4, "8 shortcuts in two lines of four");
        assert_eq!(rows[4].cards.len(), 3, "single-card feed sections flow into a grid");
        assert_eq!(rows[4].title.as_deref(), Some("More for you"));
        assert!(m.card_w >= CARD_MIN && m.card_w <= CARD_MAX);
        assert_eq!(m.cover_h, (m.card_w as f64 / 2.0).round() as u16, "square covers");
    }

    /// #55: in a narrow or short Home the shortcuts are most of what shows, and their covers sat on top of each other;
    /// there a blank row follows every line of the grid. Medium (the owner's pick) and larger Homes keep it tight. It's a
    /// rule of the Pane's size, so how many shortcuts there are never flips the look.
    #[test]
    fn small_homes_space_the_shortcut_lines_and_larger_ones_keep_them_tight() {
        let heights = |w: u16, h: u16| -> Vec<u16> { rows(&feed(), w, h, 2.0).0.iter().filter(|r| r.kind == RowKind::Shortcuts).map(|r| r.height).collect() };
        // the contact sheet's medium, big and full Homes (the Pane under the search bar)
        assert_eq!(heights(58, 16), [TILE_H, TILE_H, TILE_H + 1], "medium: tight");
        assert_eq!(heights(118, 36), [TILE_H, TILE_H + 1], "big: tight");
        assert_eq!(heights(178, 45), [TILE_H, TILE_H + 1], "full: tight");
        // tiny, narrow-tall and wide-short
        for (w, h) in [(18, 3), (22, 26), (98, 4)] {
            let hs = heights(w, h);
            assert!(!hs.is_empty() && hs.iter().all(|&x| x == TILE_H + 1), "{w}×{h}: {hs:?}");
        }
        // 5 to 16 shortcuts (always two lines or more): the same look at each size
        for (w, h) in [(18, 3), (22, 26), (98, 4), (58, 16), (58, 12), (118, 36)] {
            let spaced: Vec<bool> = [5, 8, 12, 16]
                .into_iter()
                .map(|n| {
                    let mut f = feed();
                    f.shelves[0].cards = (0..n).map(|i| f.shelves[1].cards[i % 10].clone()).collect();
                    rows(&f, w, h, 2.0).0[0].height > TILE_H
                })
                .collect();
            assert!(spaced.iter().all(|&s| s == spaced[0]), "{w}×{h}: {spaced:?}");
        }
        // what scrolls, clicks and reveals goes by the row heights: a tile still reveals whole
        let mut v = HomeView::default();
        (v.rows, _) = rows(&feed(), 22, 3, 2.0);
        v.height = 3;
        v.sel = Some(v.rows[5].cards[0]);
        v.reveal();
        let top = v.row_y(5);
        assert!(v.offset <= top && top + TILE_H <= v.offset + v.height, "the tile's two lines in view: {} at {top}", v.offset);
    }

    #[test]
    fn cards_fill_the_width_evenly() {
        // at every width and height: the first Card starts at the left margin and the last ends at the right one, with
        // room between them; the covers are about square and leave the Pane room for their words
        for w in 12..=300u16 {
            for h in [4u16, 10, 14, 16, 23, 32, 60] {
                let (rows, m) = rows(&feed(), w, h, 2.0);
                let (n, inner) = (rows.iter().find(|r| r.kind == RowKind::Shelf).unwrap().per_view, w - 2);
                let x: Vec<u16> = (0..n).map(|i| spread(i, n, m.card_w, inner)).collect();
                assert_eq!((x[0], x[n - 1] + m.card_w), (0, inner), "{w}×{h}: {n} Cards of {}", m.card_w);
                assert!(x.windows(2).all(|p| p[1] - p[0] >= m.card_w + CARD_GAP), "{w}×{h}: {x:?}");
                assert!((2 * m.cover_h).abs_diff(m.card_w) <= 1 && m.cover_h <= (h.saturating_sub(2) / 2).max(COVER_MIN_H), "{w}×{h}: {m:?}");
            }
        }
    }

    #[test]
    fn short_panes_get_smaller_square_covers() {
        let (_, tall) = rows(&feed(), 110, 40, 2.0);
        let (rows, short) = rows(&feed(), 110, 16, 2.0);
        assert!(short.cover_h < tall.cover_h && short.cover_h == 7);
        assert_eq!(short.card_w, 13, "still square");
        assert!(rows[2].per_view > 6, "more Cards per Shelf instead");
    }

    #[test]
    fn navigation_moves_by_card_and_row_and_reveals() {
        let mut v = HomeView::default();
        (v.rows, _) = rows(&feed(), 110, 40, 2.0);
        // room for one Shelf, not for the shortcuts above it as well
        v.height = v.rows[2].height + 1;
        v.move_sel(0, 0);
        assert_eq!(v.sel, Some(CardRef { shelf: 0, card: 0 }));
        v.move_sel(0, 2); // down into the first Shelf
        assert_eq!(v.sel, Some(CardRef { shelf: 1, card: 0 }));
        let (top, h) = (v.row_y(2), v.rows[2].height);
        assert!(v.offset <= top && top + h - 1 <= v.offset + v.height, "scrolled so the whole row is in view");
        let per = v.rows[2].per_view;
        for _ in 0..per {
            v.move_sel(1, 0);
        }
        assert_eq!(v.sel, Some(CardRef { shelf: 1, card: per }));
        assert_eq!(v.first(1), 1, "the Shelf scrolled sideways by one Card");
        v.move_sel(0, 1); // the next row is shorter: clamp to its last Card
        assert_eq!(v.sel, Some(CardRef { shelf: 2, card: 2 }));
        v.scroll_lines(1000);
        assert_eq!(v.offset, v.row_y(v.rows.len()) - v.height, "no further than the end");
        v.scroll_lines(-3);
        assert_eq!(v.offset, v.row_y(v.rows.len()) - v.height - 3, "by lines");
        v.scroll_shelf(2, 100);
        assert_eq!(v.first(1), 10 - per);
    }

    #[test]
    fn a_new_feed_keeps_the_selection_on_its_card_and_each_shelf_its_scroll() {
        // (#23) the second Shelf selected four Cards in, scrolled sideways by two
        let mut old = feed();
        for (i, s) in old.shelves.iter_mut().enumerate() {
            s.title = format!("Shelf {i}");
            s.cards.iter_mut().for_each(|c| c.uri = format!("{}/{i}", c.uri));
        }
        let mut v = HomeView { sel: Some(CardRef { shelf: 1, card: 4 }), ..Default::default() };
        v.scroll.insert(1, 2);
        // a Shelf arrives on top and the selected Card moves one along
        let mut new = old.clone();
        new.shelves.insert(0, Shelf { id: String::new(), title: "New".into(), kind: "shelf".into(), cards: feed().shelves[2].cards.clone() });
        let first = new.shelves[2].cards.remove(0);
        new.shelves[2].cards.push(first);
        v.refeed(&old, &new);
        assert_eq!(v.sel, Some(CardRef { shelf: 2, card: 3 }), "the same Card, on its own Shelf");
        assert_eq!(v.scroll.get(&2), Some(&2), "the Shelf kept its scroll");
        assert_eq!(v.scroll.get(&1), None);
        // the selected Card goes: the one that took its place
        // (it moves to another Shelf: the selection stays where it was, on the Card that took its place)
        let mut gone = new.clone();
        let moved = gone.shelves[2].cards.remove(3);
        gone.shelves[3].cards.push(moved);
        v.refeed(&new, &gone);
        assert_eq!(v.sel, Some(CardRef { shelf: 2, card: 3 }));
        assert_eq!(gone.shelves[2].cards[3].uri, "spotify:playlist:5/1");
    }

    #[test]
    fn clip_adds_an_ellipsis() {
        assert_eq!(house::clip("Daily Mix 1", 20), "Daily Mix 1");
        assert_eq!(house::clip("Daily Mix 1", 6), "Daily…");
    }
}
