//! Split-tree layout engine (D18). A layout is a binary tree of splits whose leaves are Panes (`pane`: each with its
//! own identity, holding a Widget or nothing).
//! Built-in designs are preset trees; user layouts are saved trees (#19); free tiling edits the tree (v1.x).

pub use crate::pane::{Pane, PaneId, Widget};
use ratatui::layout::Rect;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    /// children side by side (divider is vertical)
    Horizontal,
    /// children stacked (divider is horizontal)
    Vertical,
}

/// How a split divides its area: the *first* child's size, or the *last* child's (`Last`: a fixed right/bottom column).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Size {
    Cells(u16),
    Ratio(#[serde(serialize_with = "exact")] f32),
    Last(u16),
}

/// A ratio written as its shortest decimal (`0.58`, not `0.5799999833`), which reads back to the same f32.
fn exact<S: serde::Serializer>(r: &f32, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_f64(format!("{r}").parse().unwrap_or(*r as f64))
}

/// The floor plan: splits, and Panes at the leaves. Saved as `{ pane = { id = 3, widget = "home" } }` (an empty Pane
/// has no `widget`); older files' `{ slot = "home" }` loads as a Pane holding that Widget.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", from = "Stored")]
pub enum Node {
    Split { axis: Axis, first: Size, a: Box<Node>, b: Box<Node> },
    Pane(Pane),
}

/// A tree as a file holds it, old leaves included.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Stored {
    Split { axis: Axis, first: Size, a: Box<Stored>, b: Box<Stored> },
    /// before D87: a leaf was its Widget's name
    Slot(Widget),
    Pane(Pane),
}

impl From<Stored> for Node {
    fn from(s: Stored) -> Node {
        fn go(s: Stored) -> Node {
            match s {
                Stored::Split { axis, first, a, b } => Node::Split { axis, first, a: Box::new(go(*a)), b: Box::new(go(*b)) },
                Stored::Slot(w) => Node::Pane(Pane { id: PaneId::UNSET, widget: Some(w) }),
                Stored::Pane(p) => Node::Pane(p),
            }
        }
        let mut n = go(s);
        n.fix_ids();
        n
    }
}

/// The highest Pane identity a tree keeps as it is (`Node::fix_ids`); the room above is for new Panes.
const ID_ROOM: u32 = 1 << 30;

/// Smallest Pane we will ever produce, per axis (borders + one line of content).
pub const MIN_W: u16 = 12;
pub const MIN_H: u16 = 3;

/// Panes that hold the hole: the gravity well (its own frame) and Event Horizon's plain black hole (the Widget
/// catalogue's fact).
pub fn is_hole(w: Option<Widget>) -> bool {
    w.is_some_and(|w| crate::widget_catalogue::facts(w).hole)
}

/// The black hole's picture's widest shape, width over height in pixels (4:3, owner round 2; was 16:10): in a wider
/// Pane it is letterboxed (`visual::well::picture`), a little wider let be; in a narrower one it fills the Pane.
pub const WELL_ASPECT: f64 = 4.0 / 3.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Divider {
    /// path of child indices from the root to the split node (0 = a, 1 = b)
    pub path: Vec<u8>,
    pub axis: Axis,
    /// the split node's whole area (needed to convert a mouse position back into a size)
    pub area: Rect,
    /// the cells a mouse can grab
    pub grip: Rect,
}

impl Divider {
    /// The column (a Horizontal split's line) or row (Vertical) the line is on: the second side's first cell.
    pub fn cell(&self) -> u16 {
        match self.axis {
            Axis::Horizontal => self.grip.x + 1,
            Axis::Vertical => self.grip.y + 1,
        }
    }

    /// Where the split's area starts along the divider's axis, and how long it is.
    fn span(&self) -> (u16, u16) {
        match self.axis {
            Axis::Horizontal => (self.area.x, self.area.width),
            Axis::Vertical => (self.area.y, self.area.height),
        }
    }
}

impl Size {
    /// A ratio in range, or a fixed size that means something.
    pub(crate) fn sane(&self) -> bool {
        match *self {
            Size::Ratio(r) => r.is_finite() && (0.05..=0.95).contains(&r),
            Size::Cells(c) | Size::Last(c) => (1..=2000).contains(&c),
        }
    }

    /// The first side's length, in cells, out of `total` (before the minimums).
    fn cells(&self, total: u16) -> u16 {
        match *self {
            Size::Cells(c) => c,
            Size::Ratio(r) => (total as f32 * r.clamp(0.05, 0.95)).round() as u16,
            Size::Last(c) => total.saturating_sub(c),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Computed {
    pub panes: Vec<(Pane, Rect)>,
    pub dividers: Vec<Divider>,
}

impl Computed {
    /// Where the Pane holding `w` is (tests).
    #[cfg(test)]
    pub fn rect_of(&self, w: Widget) -> Option<Rect> {
        self.panes.iter().find(|(p, _)| p.holds(w)).map(|(_, r)| *r)
    }
    /// Where Pane `id` is.
    pub fn rect(&self, id: PaneId) -> Option<Rect> {
        self.panes.iter().find(|(p, _)| p.id == id).map(|(_, r)| *r)
    }
}

impl Node {
    /// `a` beside `b`. Panes of `b` whose identity `a` already has (two trees built apart) get fresh ones.
    pub(crate) fn split(axis: Axis, first: Size, a: Node, b: Node) -> Node {
        let mut n = Node::Split { axis, first, a: Box::new(a), b: Box::new(b) };
        n.fix_ids();
        n
    }
    /// A Pane holding `w`, on its own (`split` makes the identities of the Panes it joins unique).
    pub(crate) fn pane(w: Widget) -> Node {
        Node::Pane(Pane { id: PaneId(1), widget: Some(w) })
    }
    /// A Pane holding nothing.
    pub(crate) fn empty() -> Node {
        Node::Pane(Pane { id: PaneId(1), widget: None })
    }

    /// Every Pane an identity of its own: one without (`UNSET`) or with one already taken earlier in the tree gets
    /// a fresh one; the rest keep theirs.
    /// Identities past `ID_ROOM` (a hand-edited file) leave too little room above them for new Panes: the whole tree
    /// is numbered afresh from 1.
    pub(crate) fn fix_ids(&mut self) {
        if self.panes().iter().any(|p| p.id.0 > ID_ROOM) {
            let mut n = 0;
            self.each_pane_mut(&mut |p| {
                n += 1;
                p.id = PaneId(n);
            });
            return;
        }
        let mut seen = std::collections::HashSet::new();
        let mut next = self.next_id().0;
        self.each_pane_mut(&mut |p| {
            if p.id == PaneId::UNSET || !seen.insert(p.id) {
                p.id = PaneId(next);
                seen.insert(p.id);
                next += 1;
            }
        });
    }

    fn each_pane_mut(&mut self, f: &mut impl FnMut(&mut Pane)) {
        match self {
            Node::Pane(p) => f(p),
            Node::Split { a, b, .. } => {
                a.each_pane_mut(f);
                b.each_pane_mut(f);
            }
        }
    }

    /// An identity no Pane in this tree has.
    pub fn next_id(&self) -> PaneId {
        // (a tree's identities stay at most `ID_ROOM` plus its edits since: never near the top of the range)
        PaneId(self.panes().iter().map(|p| p.id.0).max().unwrap_or(0).saturating_add(1))
    }

    // ── the built-in Designs' trees (D102), each with a simpler one for a small window ──

    fn beside(ratio: f32, a: Node, b: Node) -> Node {
        Node::split(Axis::Horizontal, Size::Ratio(ratio), a, b)
    }
    fn over(ratio: f32, a: Node, b: Node) -> Node {
        Node::split(Axis::Vertical, Size::Ratio(ratio), a, b)
    }

    /// Singularity: the library over the stream | the gravity well over Home | lyrics, queue, spectrum.
    pub fn singularity() -> Node {
        use Widget::*;
        let p = Node::pane;
        let right = Node::over(0.4, p(Lyrics), Node::over(0.6, p(Queue), p(Fft)));
        Node::beside(0.18, Node::over(0.7, p(Library), p(Stream)), Node::beside(0.66, Node::over(0.55, p(Well), p(Home)), right))
    }
    pub fn singularity_compact() -> Node {
        use Widget::*;
        let p = Node::pane;
        Node::beside(0.28, p(Library), Node::beside(0.55, Node::over(0.5, p(Well), p(Home)), Node::over(0.5, p(Lyrics), p(Queue))))
    }

    /// Golden Hour: three bands on the same two columns. The title and the lyrics; now playing, the oscilloscope and
    /// the listening calendar; the library, Home and the queue.
    pub fn golden_hour() -> Node {
        use Widget::*;
        let p = Node::pane;
        let middle = Node::beside(0.66, Node::beside(0.3, p(NowPlaying), p(Scope)), p(Listening));
        let bottom = Node::beside(0.66, Node::beside(0.3, p(Library), p(Home)), p(Queue));
        Node::over(0.26, Node::beside(0.66, p(Marquee), p(Lyrics)), Node::over(0.45, middle, bottom))
    }
    pub fn golden_hour_compact() -> Node {
        use Widget::*;
        let p = Node::pane;
        Node::over(0.37, Node::beside(0.6, p(Marquee), p(Lyrics)), Node::beside(0.27, p(Library), Node::beside(0.5, p(Home), p(Queue))))
    }

    /// Cockpit: three gauges above (the title, the oscilloscope, the terrain), the controls below (library, Home, the
    /// queue over lyrics, the patch bay).
    pub fn cockpit() -> Node {
        use Widget::*;
        let p = Node::pane;
        let top = Node::beside(0.745, Node::beside(0.456, p(Marquee), p(Scope)), p(Contour));
        let controls = Node::beside(0.268, p(Library), Node::beside(0.62, p(Home), Node::over(0.5, p(Queue), p(Lyrics))));
        Node::over(0.38, top, Node::beside(0.745, controls, p(PatchBay)))
    }
    pub fn cockpit_compact() -> Node {
        use Widget::*;
        let p = Node::pane;
        Node::beside(0.6, Node::over(0.3, p(Marquee), Node::beside(0.48, p(Library), p(Home))), Node::over(0.34, p(Scope), Node::over(0.5, p(Queue), p(Lyrics))))
    }

    /// Atlas: now playing over the library | the contour map over Home and the queue over lyrics.
    pub fn atlas() -> Node {
        use Widget::*;
        let p = Node::pane;
        let below = Node::beside(0.52, p(Home), Node::over(0.5, p(Queue), p(Lyrics)));
        Node::beside(0.24, Node::over(0.5, p(NowPlaying), p(Library)), Node::over(0.52, p(Contour), below))
    }
    pub fn atlas_compact() -> Node {
        use Widget::*;
        let p = Node::pane;
        Node::beside(0.28, p(Library), Node::over(0.45, p(Contour), Node::beside(0.34, p(Home), Node::beside(0.5, p(Queue), p(Lyrics)))))
    }

    /// Karaoke: a stage across the whole width, and the rest in the pit.
    pub fn karaoke() -> Node {
        use Widget::*;
        let p = Node::pane;
        Node::over(0.62, p(Karaoke), Node::beside(0.2, p(Library), Node::beside(0.5, p(Home), Node::beside(0.5, p(Queue), p(Lyrics)))))
    }
    pub fn karaoke_compact() -> Node {
        use Widget::*;
        let p = Node::pane;
        Node::over(0.5, p(Karaoke), Node::beside(0.25, p(Library), Node::beside(0.34, p(Home), Node::beside(0.5, p(Queue), p(Lyrics)))))
    }

    /// Terminal: the library over `top` | Home over the lyrics log and the queue | rain at full height | the
    /// oscilloscope over the spectrum.
    pub fn terminal() -> Node {
        use Widget::*;
        let p = Node::pane;
        let middle = Node::over(0.56, p(Home), Node::beside(0.5, p(Lyrics), p(Queue)));
        // (at 120 columns the oscilloscope just has its smallest size)
        let right = Node::beside(0.53, p(Rain), Node::over(0.5, p(Scope), p(Fft)));
        Node::beside(0.2, Node::over(0.66, p(Library), p(Top)), Node::beside(0.5, middle, right))
    }
    pub fn terminal_compact() -> Node {
        use Widget::*;
        let p = Node::pane;
        Node::beside(0.28, p(Library), Node::beside(0.7, Node::over(0.5, p(Home), Node::beside(0.5, p(Queue), p(Lyrics))), p(Rain)))
    }

    /// Classic+: the desktop app's shape. Library | Home over lyrics | now playing over the queue.
    pub fn classic() -> Node {
        use Widget::*;
        let p = Node::pane;
        Node::beside(0.2, p(Library), Node::beside(0.7, Node::over(0.7, p(Home), p(Lyrics)), Node::over(0.62, p(NowPlaying), p(Queue))))
    }
    pub fn classic_compact() -> Node {
        use Widget::*;
        let p = Node::pane;
        Node::beside(0.28, p(Library), Node::beside(0.55, p(Home), Node::over(0.37, p(NowPlaying), Node::over(0.5, p(Queue), p(Lyrics)))))
    }

    /// Eight Panes of all kinds, for tests of moving and sizing them: library over stream | Home over the queue | the
    /// well, lyrics, loudness beside the spectrum (the Singularity design before D102).
    #[cfg(test)]
    pub fn eight_panes() -> Node {
        use Axis::*;
        use Size::*;
        let left = Node::split(Vertical, Ratio(0.68), Node::pane(Widget::Library), Node::pane(Widget::Stream));
        let mid = Node::split(Vertical, Ratio(0.52), Node::pane(Widget::Home), Node::pane(Widget::Queue));
        let instruments = Node::split(Horizontal, Ratio(0.5), Node::pane(Widget::Loudness), Node::pane(Widget::Fft));
        let right = Node::split(Vertical, Ratio(0.44), Node::pane(Widget::Well), Node::split(Vertical, Ratio(0.57), Node::pane(Widget::Lyrics), instruments));
        Node::split(Horizontal, Cells(30), left, Node::split(Horizontal, Ratio(0.65), mid, right))
    }

    /// Event Horizon as it was before it became Singularity's second Theme (D102): saved Designs may still have it.
    #[cfg(test)]
    pub fn event_horizon() -> Node {
        use Axis::*;
        use Size::*;
        let mid = Node::split(Vertical, Ratio(0.62), Node::pane(Widget::Home), Node::pane(Widget::Queue));
        let right = Node::split(Vertical, Ratio(0.64), Node::pane(Widget::Hole), Node::pane(Widget::Lyrics));
        Node::split(Horizontal, Cells(28), Node::pane(Widget::Library), Node::split(Horizontal, Ratio(0.54), mid, right))
    }

    /// The least room this subtree needs along `axis`: the Pane minimum, summed along a split's own axis. Whatever the
    /// Panes hold (D87: moving a Widget never changes the floor plan; what a Widget asks for on top is `valid`'s).
    pub(crate) fn min_len(&self, axis: Axis) -> u16 {
        match self {
            Node::Pane(_) => match axis {
                Axis::Horizontal => MIN_W,
                Axis::Vertical => MIN_H,
            },
            Node::Split { axis: own, a, b, .. } if *own == axis => a.min_len(axis) + b.min_len(axis),
            Node::Split { a, b, .. } => a.min_len(axis).max(b.min_len(axis)),
        }
    }

    /// The Panes, in order.
    pub fn panes(&self) -> Vec<Pane> {
        match self {
            Node::Pane(p) => vec![*p],
            Node::Split { a, b, .. } => {
                let mut v = a.panes();
                v.extend(b.panes());
                v
            }
        }
    }

    /// The Widgets on screen, in order (empty Panes add none).
    pub fn widgets(&self) -> Vec<Widget> {
        self.panes().into_iter().filter_map(|p| p.widget).collect()
    }

    /// The Pane holding `w`.
    pub fn pane_of(&self, w: Widget) -> Option<PaneId> {
        self.panes().into_iter().find(|p| p.holds(w)).map(|p| p.id)
    }

    /// Pane `id`, if it is in this tree.
    pub fn get(&self, id: PaneId) -> Option<Pane> {
        self.panes().into_iter().find(|p| p.id == id)
    }

    /// What Pane `id` holds (None: it's empty, or not in this tree).
    pub fn widget_in(&self, id: PaneId) -> Option<Widget> {
        self.get(id).and_then(|p| p.widget)
    }

    /// Where every Pane and line is drawn over `area`. Only the floor plan decides it, never what the Panes hold (D87:
    /// moving a Widget, the gravity well's included, never moves a Pane; #48).
    pub fn compute(&self, area: Rect) -> Computed {
        let mut out = Computed::default();
        self.compute_into(area, &mut Vec::new(), &mut out);
        out
    }

    /// Where Pane `id` is: child indices from the root (0 = a, 1 = b).
    pub(crate) fn path_of(&self, id: PaneId) -> Option<Vec<u8>> {
        match self {
            Node::Pane(p) => (p.id == id).then(Vec::new),
            Node::Split { a, b, .. } => [a, b].into_iter().enumerate().find_map(|(i, c)| {
                let mut p = c.path_of(id)?;
                p.insert(0, i as u8);
                Some(p)
            }),
        }
    }

    pub(crate) fn at_path(&self, path: &[u8]) -> Option<&Node> {
        match (path.split_first(), self) {
            (None, n) => Some(n),
            (Some((0, rest)), Node::Split { a, .. }) => a.at_path(rest),
            (Some((_, rest)), Node::Split { b, .. }) => b.at_path(rest),
            _ => None,
        }
    }

    fn compute_into(&self, area: Rect, path: &mut Vec<u8>, out: &mut Computed) {
        match self {
            Node::Pane(p) => out.panes.push((*p, area)),
            Node::Split { axis, first, a, b } => {
                let total = match axis {
                    Axis::Horizontal => area.width,
                    Axis::Vertical => area.height,
                };
                let (min_a, min_b) = (a.min_len(*axis), b.min_len(*axis));
                let want = first.cells(total);
                // keep both sides at least as big as their own Panes need when there is room; otherwise share the
                // room in proportion to those needs
                let n = if total >= min_a + min_b { want.clamp(min_a, total - min_b) } else { (total as u32 * min_a as u32 / (min_a + min_b).max(1) as u32) as u16 };
                let (ra, rb, grip) = match axis {
                    Axis::Horizontal => (
                        Rect::new(area.x, area.y, n, area.height),
                        Rect::new(area.x + n, area.y, total - n, area.height),
                        Rect::new((area.x + n).saturating_sub(1), area.y, 2, area.height),
                    ),
                    Axis::Vertical => (
                        Rect::new(area.x, area.y, area.width, n),
                        Rect::new(area.x, area.y + n, area.width, total - n),
                        Rect::new(area.x, (area.y + n).saturating_sub(1), area.width, 2),
                    ),
                };
                out.dividers.push(Divider { path: path.clone(), axis: *axis, area, grip });
                path.push(0);
                a.compute_into(ra, path, out);
                path.pop();
                path.push(1);
                b.compute_into(rb, path, out);
                path.pop();
            }
        }
    }

    pub(crate) fn at_path_mut(&mut self, path: &[u8]) -> Option<&mut Node> {
        match (path.split_first(), self) {
            (None, n) => Some(n),
            (Some((0, rest)), Node::Split { a, .. }) => a.at_path_mut(rest),
            (Some((_, rest)), Node::Split { b, .. }) => b.at_path_mut(rest),
            _ => None,
        }
    }

    /// Where `d`'s boundary sits: the column/row `drag` would leave it at.
    pub fn boundary(&self, d: &Divider) -> Option<u16> {
        let (start, total) = d.span();
        let Some(Node::Split { first, .. }) = self.at_path(&d.path) else { return None };
        Some(start + first.cells(total))
    }

    /// The lines parallel to `moved` (a line that just moved, from where it was in `before`: this tree's floor plan
    /// before) back on the cells they had, on its far side (`far`: 0 = its split's first side, 1 = the second; None:
    /// both, for a line dragged by itself), as far as the Pane minimums let them. A line sized by a ratio of what its
    /// split leaves would otherwise shift with the moved one (Q272: growing a left Pane moved the right column's edge).
    /// A line already on its cell is left as it is, and one that would need a ratio out of the sane range moves as
    /// before, in proportion. The near side (the grown or shrunk Pane's own) keeps sharing in proportion (D91).
    pub(crate) fn hold_lines(&mut self, before: &Computed, moved: &Divider, far: Option<u8>, area: Rect) {
        let k = moved.path.len();
        let held = before.dividers.iter().filter(|d| d.axis == moved.axis && d.path.len() > k && d.path.starts_with(&moved.path) && far.is_none_or(|f| d.path[k] == f));
        for old in held {
            let Some(now) = self.compute(area).dividers.into_iter().find(|d| d.path == old.path) else { continue };
            if now.cell() == old.cell() {
                continue;
            }
            let mut n = self.clone();
            n.drag(&now, old.cell());
            if matches!(n.at_path(&old.path), Some(Node::Split { first, .. }) if first.sane()) {
                *self = n;
            }
        }
    }

    /// Move a divider so the boundary sits at mouse column/row `pos`. Keeps the size's kind
    /// (fixed cells stay fixed, ratios stay ratios) so window resizes behave as the preset intended.
    pub fn drag(&mut self, d: &Divider, pos: u16) {
        let (start, total) = d.span();
        let Some(Node::Split { a, b, .. }) = self.at_path_mut(&d.path) else { return };
        let (min_a, min_b) = (a.min_len(d.axis), b.min_len(d.axis));
        if total < min_a + min_b {
            return;
        }
        let n = pos.saturating_sub(start).clamp(min_a, total - min_b);
        if let Some(Node::Split { first, .. }) = self.at_path_mut(&d.path) {
            *first = match first {
                Size::Cells(_) => Size::Cells(n),
                Size::Ratio(_) => Size::Ratio(n as f32 / total as f32),
                Size::Last(_) => Size::Last(total - n),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_tile_the_area_exactly() {
        let designs = [Node::eight_panes(), Node::event_horizon(), Node::singularity(), Node::golden_hour(), Node::cockpit(), Node::atlas(), Node::karaoke(), Node::terminal(), Node::classic()];
        for ((w, h), d) in [(80, 24), (120, 40), (300, 80), (40, 10)].into_iter().flat_map(|s| designs.iter().map(move |d| (s, d))) {
            let area = Rect::new(0, 0, w, h);
            let c = d.compute(area);
            let cells: u32 = c.panes.iter().map(|(_, r)| r.width as u32 * r.height as u32).sum();
            assert_eq!(cells, w as u32 * h as u32, "{w}x{h}");
            for (i, (_, a)) in c.panes.iter().enumerate() {
                assert!(a.width > 0 && a.height > 0, "zero-size slot at {w}x{h}");
                for (_, b) in c.panes.iter().skip(i + 1) {
                    assert!(a.intersection(*b).is_empty(), "overlap at {w}x{h}");
                }
            }
        }
    }

    #[test]
    fn dragging_any_divider_anywhere_never_overlaps_or_vanishes() {
        for preset in [Node::eight_panes(), Node::event_horizon(), Node::singularity(), Node::golden_hour(), Node::cockpit(), Node::atlas(), Node::karaoke(), Node::terminal(), Node::classic()] {
            for (w, h) in [(80, 24), (160, 48), (300, 90)] {
                let area = Rect::new(0, 0, w, h);
                for pos in [0u16, 1, 5, w / 3, w / 2, w - 3, w, u16::MAX] {
                    let mut n = preset.clone();
                    for i in 0..n.compute(area).dividers.len() {
                        let d = n.compute(area).dividers[i].clone();
                        let p = if d.axis == Axis::Vertical { pos.min(h + 5) } else { pos };
                        n.drag(&d, p);
                    }
                    let c = n.compute(area);
                    let cells: u32 = c.panes.iter().map(|(_, r)| r.width as u32 * r.height as u32).sum();
                    assert_eq!(cells, w as u32 * h as u32, "{w}x{h} after dragging to {pos}");
                    for (i, (sa, a)) in c.panes.iter().enumerate() {
                        assert!(a.width >= MIN_W.min(w / 4) && a.height >= MIN_H.min(h / 6), "{sa:?} shrank to {a:?} at {w}x{h} (pos {pos})");
                        for (_, b) in c.panes.iter().skip(i + 1) {
                            assert!(a.intersection(*b).is_empty(), "overlap at {w}x{h}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn every_design_has_home_the_library_the_queue_and_lyrics() {
        // owner rule (D43): the rest is each Design's own
        for (name, d) in crate::design::DESIGNS.iter().flat_map(|d| [(d.id, (d.layout)()), (d.id, (d.compact)())]) {
            let slots = d.widgets();
            for must in [Widget::Home, Widget::Library, Widget::Queue, Widget::Lyrics] {
                assert!(slots.contains(&must), "{name} has no {must}: {slots:?}");
            }
        }
    }

    #[test]
    fn what_a_pane_holds_never_moves_a_pane() {
        // the gravity well in any Pane: every Pane is where the floor plan alone puts it (#48)
        let n = Node::singularity();
        let plain: Vec<Rect> = crate::arrangement::outline(&n).compute(Rect::new(0, 0, 264, 63)).panes.into_iter().map(|(_, r)| r).collect();
        let well = n.pane_of(Widget::Well).unwrap();
        for p in n.panes() {
            let mut m = n.clone();
            m.put(well, p.widget);
            m.put(p.id, Some(Widget::Well));
            let got: Vec<Rect> = m.compute(Rect::new(0, 0, 264, 63)).panes.into_iter().map(|(_, r)| r).collect();
            assert_eq!(got, plain, "the well in {:?}'s Pane", p.widget);
        }
    }

    #[test]
    fn a_tree_survives_toml_exactly() {
        let mut n = Node::singularity();
        let area = Rect::new(0, 0, 173, 51);
        let d = n.compute(area).dividers[1].clone();
        n.drag(&d, 97);
        let doc = singularity_config::toml_edit::ser::to_document(&n).unwrap();
        let text = doc.to_string();
        assert!(!text.contains("99999"), "ratios are written short:\n{text}");
        let back: Node = singularity_config::toml_edit::de::from_str(&text).unwrap();
        assert_eq!(back, n);
    }

    #[test]
    fn dragging_respects_minimums_and_kind() {
        let mut n = Node::eight_panes();
        let area = Rect::new(0, 0, 160, 50);
        let c = n.compute(area);
        let root = c.dividers[0].clone();
        n.drag(&root, 2); // way too far left
        let c2 = n.compute(area);
        let lib = c2.rect_of(Widget::Library).unwrap();
        assert_eq!(lib.width, MIN_W);
        assert!(matches!(n, Node::Split { first: Size::Cells(_), .. }));
    }
}
